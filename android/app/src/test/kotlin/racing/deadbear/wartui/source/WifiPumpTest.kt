package racing.deadbear.wartui.source

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.Arguments
import org.junit.jupiter.params.provider.MethodSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.atLeastOnce
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.never
import org.mockito.kotlin.stub
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.core.WifiResult
import racing.deadbear.wartui.core.WifiSecurity
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import java.util.stream.Stream
import kotlin.time.Duration.Companion.seconds

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class WifiPumpTest {
    @Mock private lateinit var scanner: WifiScanner

    @Mock private lateinit var sink: WifiSink

    private val broadcasts = MutableSharedFlow<Boolean>()

    private val granted = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    /** Scanning wanted from the start, and for good. */
    private fun scanningHolds(on: Boolean = true) {
        whenever(sink.scanning()).thenReturn(on)
        sink.stub { onBlocking { nextScanning(any()) } doSuspendableAnswer { awaitCancellation() } }
    }

    /** Wi-Fi present, with location services and scanning on. */
    private fun nothingInTheWay() {
        whenever(scanner.hasWifi).thenReturn(true)
        whenever(scanner.locationEnabled()).thenReturn(flowOf(true))
        whenever(scanner.scanAvailable()).thenReturn(flowOf(true))
    }

    /** Scans Android [throttles], each [started] or refused, ending in [broadcasts]. */
    private fun scans(
        throttles: Boolean,
        started: Boolean,
    ) {
        nothingInTheWay()
        whenever(scanner.throttled()).thenReturn(throttles)
        whenever(scanner.startScan()).thenReturn(started)
        whenever(scanner.scanDone()).thenReturn(broadcasts)
    }

    private fun TestScope.pump(permissions: MutableStateFlow<PermissionState> = granted) {
        WifiPump(
            scanner = scanner,
            sink = sink,
            permissions = permissions,
            wallNow = { WALL_MS + testScheduler.currentTime },
            elapsedNowMicros = { BOOT_US + testScheduler.currentTime * 1_000 },
            bench = NoBenchLog,
            pacing = WifiPacing(reportEvery = REPORT_EVERY.seconds),
            scope = backgroundScope,
        )
        runCurrent()
    }

    /** The elapsed clock, in microseconds, [ms] after the pump started. */
    private fun at(ms: Long) = BOOT_US + ms * 1_000

    private fun reports(): List<SourceReport> =
        argumentCaptor<SourceReport>()
            .also { verify(sink, atLeastOnce()).report(it.capture()) }
            .allValues

    /** Each distinct state in the order reported, repeats folded. */
    private fun changes(): List<SourceReport> = reports().fold(emptyList()) { seen, it -> if (seen.lastOrNull() == it) seen else seen + it }

    private fun pushed(count: Int = 1): List<List<WifiResult>> =
        argumentCaptor<List<WifiResult>>()
            .also { verify(sink, times(count)).push(it.capture()) }
            .allValues

    private fun takes() = whenever(sink.push(any())).thenReturn(SourceTally(1u, 0u, 0u, 0u))

    @Test
    fun `wifi pump reports waiting when throttled scans are refused`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = false)
            pump()

            advanceTimeBy(32_000)
            runCurrent()

            verify(scanner, times(2)).startScan()
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING), changes())
        }

    @Test
    fun `wifi pump pushes system scan results when its own scans are refused`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = false)
            takes()
            pump()
            advanceTimeBy(32_000)
            runCurrent()

            // Another app's scan ends: its results are taken all the same.
            advanceTimeBy(1_000)
            whenever(scanner.results()).thenReturn(listOf(result(BSSID_A, at(33_000))))
            broadcasts.emit(true)
            runCurrent()

            assertEquals(BSSID_A, pushed().single().single().bssid)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `wifi pump does not push result again when its stamp was already pushed`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            takes()
            pump()
            val first = result(BSSID_A, at(0))
            whenever(scanner.results()).thenReturn(listOf(first))
            broadcasts.emit(true)
            runCurrent()

            // Android hands its cache back with the next scan's result beside it.
            whenever(scanner.results()).thenReturn(listOf(first, result(BSSID_B, at(500))))
            broadcasts.emit(true)
            runCurrent()

            assertEquals(listOf(listOf(BSSID_A), listOf(BSSID_B)), pushed(2).map { batch -> batch.map { it.bssid } })
        }

    @Test
    fun `wifi pump does not push result again when a read between came back empty`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            takes()
            pump()
            val heard = listOf(result(BSSID_A, at(0)), result(BSSID_B, at(0)))
            whenever(scanner.results()).thenReturn(heard, emptyList(), heard)
            broadcasts.emit(true)
            runCurrent()

            // A read refused, or Android briefly holding nothing, then its cache again.
            broadcasts.emit(true)
            runCurrent()
            broadcasts.emit(true)
            runCurrent()

            assertEquals(listOf(BSSID_A, BSSID_B), pushed().single().map { it.bssid })
        }

    @Test
    fun `wifi pump does not push result again when location services come back on`() =
        runTest {
            scanningHolds()
            val locationOn = MutableStateFlow(true)
            whenever(scanner.hasWifi).thenReturn(true)
            whenever(scanner.locationEnabled()).thenReturn(locationOn)
            whenever(scanner.scanAvailable()).thenReturn(flowOf(true))
            whenever(scanner.throttled()).thenReturn(true)
            whenever(scanner.startScan()).thenReturn(true)
            whenever(scanner.scanDone()).thenReturn(broadcasts)
            takes()
            pump()
            whenever(scanner.results()).thenReturn(listOf(result(BSSID_A, at(0))))
            broadcasts.emit(true)
            runCurrent()

            locationOn.value = false
            runCurrent()
            locationOn.value = true
            runCurrent()
            // The first broadcast after: Android's cache still holds the result already pushed.
            broadcasts.emit(true)
            runCurrent()

            pushed()
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.RADIO_OFF, SourceReport.RUNNING), changes())
        }

    @Test
    fun `wifi pump does not push result when stamped before scanning started`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            pump()
            whenever(scanner.results()).thenReturn(listOf(result(BSSID_A, at(0) - 1)))

            broadcasts.emit(true)
            runCurrent()

            verify(sink, never()).push(any())
        }

    @Test
    fun `wifi pump pushes 6 ghz frequency when result is 6 ghz`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            takes()
            pump()
            whenever(scanner.results()).thenReturn(listOf(result(BSSID_A, at(0), mhz = 6135)))

            broadcasts.emit(true)
            runCurrent()

            assertEquals(6135u, pushed().single().single().freqMhz)
        }

    @Test
    fun `wifi pump stamps heard time from result age when pushing`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            takes()
            pump()
            advanceTimeBy(3_000)
            runCurrent()
            // Heard 1.2 s before it arrived.
            whenever(scanner.results()).thenReturn(listOf(result(BSSID_A, at(1_800))))

            broadcasts.emit(true)
            runCurrent()

            val sent = pushed().single().single()
            assertEquals(WALL_MS + 3_000 - 1_200, sent.heardAtMs)
            assertEquals(WifiSecurity.WPA2_PSK, sent.security)
            assertEquals(-61, sent.rssi)
            assertArrayEquals("lab".toByteArray(), sent.ssid)
        }

    @Test
    fun `wifi pump reports radio off when scanning is unavailable`() =
        runTest {
            scanningHolds()
            whenever(scanner.hasWifi).thenReturn(true)
            whenever(scanner.locationEnabled()).thenReturn(flowOf(true))
            whenever(scanner.scanAvailable()).thenReturn(flowOf(false))
            pump()

            assertEquals(listOf(SourceReport.RADIO_OFF), changes())
            verify(scanner, never()).startScan()
        }

    @Test
    fun `wifi pump reports radio off when location services are off`() =
        runTest {
            scanningHolds()
            whenever(scanner.hasWifi).thenReturn(true)
            whenever(scanner.locationEnabled()).thenReturn(flowOf(false))
            whenever(scanner.scanAvailable()).thenReturn(flowOf(true))
            pump()

            assertEquals(listOf(SourceReport.RADIO_OFF), changes())
            verify(scanner, never()).startScan()
        }

    @ParameterizedTest
    @MethodSource("refusals")
    fun `wifi pump reports refused when precise location is not granted`(location: PermissionState) =
        runTest {
            scanningHolds()
            nothingInTheWay()
            pump(MutableStateFlow(location))

            assertEquals(listOf(SourceReport.REFUSED), changes())
            verify(scanner, never()).startScan()
        }

    @Test
    fun `wifi pump reports absent when phone has no wifi`() =
        runTest {
            scanningHolds()
            whenever(scanner.hasWifi).thenReturn(false)
            pump()

            assertEquals(listOf(SourceReport.ABSENT), changes())
            verify(scanner, never()).startScan()
        }

    @Test
    fun `wifi pump reports off and starts no scan when capture does not want scanning`() =
        runTest {
            scanningHolds(on = false)
            pump()

            assertEquals(listOf(SourceReport.OFF), reports())
            verify(scanner, never()).startScan()
        }

    @Test
    fun `wifi pump reports off and stops scanning when capture ends`() =
        runTest {
            val wanted = MutableStateFlow(true)
            whenever(sink.scanning()).thenReturn(true)
            sink.stub {
                onBlocking { nextScanning(any()) } doSuspendableAnswer { call ->
                    val was = call.getArgument<Boolean>(0)
                    wanted.first { it != was }
                }
            }
            scans(throttles = true, started = true)
            pump()

            wanted.value = false
            runCurrent()
            advanceTimeBy(64_000)
            runCurrent()

            assertEquals(listOf(SourceReport.RUNNING, SourceReport.OFF), changes())
            verify(scanner, times(1)).startScan()
        }

    @Test
    fun `wifi pump scans every 32 s when throttled`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            pump()

            advanceTimeBy(31_999)
            verify(scanner, times(1)).startScan()
            advanceTimeBy(1)
            runCurrent()
            verify(scanner, times(2)).startScan()
            advanceTimeBy(32_000)
            runCurrent()
            verify(scanner, times(3)).startScan()
        }

    @Test
    fun `wifi pump scans as results arrive and no sooner than 2 s apart when unthrottled`() =
        runTest {
            scanningHolds()
            scans(throttles = false, started = true)
            whenever(scanner.results()).thenReturn(emptyList())
            pump()

            // The first scan's results come in 0.5 s: the next waits for the 2 s floor.
            advanceTimeBy(500)
            broadcasts.emit(true)
            runCurrent()
            advanceTimeBy(1_499)
            verify(scanner, times(1)).startScan()
            advanceTimeBy(1)
            runCurrent()
            verify(scanner, times(2)).startScan()

            // The second's come in 4 s: the next starts at once.
            advanceTimeBy(4_000)
            broadcasts.emit(true)
            runCurrent()
            verify(scanner, times(3)).startScan()

            // The third's never come: the next starts 10 s on.
            advanceTimeBy(9_999)
            verify(scanner, times(3)).startScan()
            advanceTimeBy(1)
            runCurrent()
            verify(scanner, times(4)).startScan()
        }

    @Test
    fun `wifi pump reports state again each interval when nothing changes`() =
        runTest {
            scanningHolds()
            scans(throttles = true, started = true)
            pump()

            advanceTimeBy(REPORT_EVERY * 4_000)
            runCurrent()

            // At 0, 5, 10, 15 and 20 s.
            assertEquals(List(5) { SourceReport.RUNNING }, reports())
        }

    private companion object {
        const val WALL_MS = 1_700_000_000_000L
        const val BOOT_US = 3_000_000_000L
        const val REPORT_EVERY = 5L

        // Locally administered, so they name no real access point.
        const val BSSID_A = "02:00:5e:10:44:c0"
        const val BSSID_B = "02:00:5e:10:44:c1"

        fun result(
            bssid: String,
            atMicros: Long,
            mhz: Int = 2437,
        ) = PlatformScan(
            bssid = bssid,
            ssidBytes = "lab".toByteArray(),
            capabilities = "[WPA2-PSK-CCMP][RSN-PSK-CCMP][ESS]",
            frequencyMhz = mhz,
            level = -61,
            timestampMicros = atMicros,
            rcoi = null,
        )

        @JvmStatic
        fun refusals(): Stream<Arguments> =
            Stream.of(
                Arguments.of(PermissionState(Grant.Granted, Grant.DeniedForGood, Grant.Granted)),
                Arguments.of(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true)),
                Arguments.of(PermissionState(Grant.Granted, Grant.NotAsked, Grant.Granted)),
            )
    }
}
