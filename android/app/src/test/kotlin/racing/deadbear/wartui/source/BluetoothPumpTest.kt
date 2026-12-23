package racing.deadbear.wartui.source

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.emitAll
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.flow
import kotlinx.coroutines.flow.flowOf
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertArrayEquals
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.CsvSource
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
import racing.deadbear.wartui.appcore.BenchLog
import racing.deadbear.wartui.appcore.NoBenchLog
import racing.deadbear.wartui.core.BluetoothResult
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import kotlin.time.Duration.Companion.seconds

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class BluetoothPumpTest {
    @Mock private lateinit var scanner: BluetoothScanner

    @Mock private lateinit var sink: BluetoothSink

    private val events = MutableSharedFlow<BluetoothScanEvent>(extraBufferCapacity = 64)

    private val wanted = MutableStateFlow(true)

    private val bluetoothOn = MutableStateFlow(true)

    private val granted = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    /** When each scan started and stopped, in milliseconds after the pump did. */
    private val starts = mutableListOf<Long>()
    private val stops = mutableListOf<Long>()

    private val lines = mutableListOf<String>()

    /** The capture wants scanning as [wanted] says. */
    private fun scanningFollowsWanted() {
        whenever(sink.scanning()).thenAnswer { wanted.value }
        sink.stub {
            onBlocking { nextScanning(any()) } doSuspendableAnswer { call ->
                val was = call.getArgument<Boolean>(0)
                wanted.first { it != was }
            }
        }
    }

    /** Scans that hear [events], each noted in [starts] and [stops]. */
    private fun TestScope.scans() = scansGive { events }

    /** Scans that each hear what [heard] gives, and then nothing. */
    private fun TestScope.scansGive(heard: () -> Flow<BluetoothScanEvent>) {
        scanningFollowsWanted()
        whenever(scanner.hasBluetooth).thenReturn(true)
        whenever(scanner.locationEnabled()).thenReturn(flowOf(true))
        whenever(scanner.bluetoothOn()).thenReturn(bluetoothOn)
        whenever(scanner.scan(BluetoothScanMode.Balanced)).thenAnswer {
            flow {
                starts += testScheduler.currentTime
                try {
                    emitAll(heard())
                    awaitCancellation()
                } finally {
                    stops += testScheduler.currentTime
                }
            }
        }
    }

    private fun TestScope.pump(bench: BenchLog = NoBenchLog) {
        BluetoothPump(
            scanner = scanner,
            sink = sink,
            permissions = granted,
            wallNow = { WALL_MS + testScheduler.currentTime },
            elapsedNowMicros = { BOOT_US + testScheduler.currentTime * 1_000 },
            bench = bench,
            pacing = BluetoothPacing(reportEvery = REPORT_EVERY.seconds),
            scope = backgroundScope,
        )
        runCurrent()
    }

    /** The bonded devices from now on, or null for a phone that does not say. None until called. */
    private fun bonds(addresses: Set<String>?) = whenever(scanner.bonded()).thenReturn(addresses)

    private fun TestScope.pass(ms: Long) {
        advanceTimeBy(ms)
        runCurrent()
    }

    private fun hear(vararg adverts: PlatformAdvert) = adverts.forEach { assertTrue(events.tryEmit(BluetoothScanEvent.Heard(it))) }

    /** [ADDRESS_A] heard at once and then each second, for [seconds]. */
    private fun TestScope.hearFor(seconds: Int) =
        repeat(seconds) {
            hear(advert(ADDRESS_A, at(testScheduler.currentTime)))
            pass(1_000)
        }

    private fun reports(): List<SourceReport> =
        argumentCaptor<SourceReport>()
            .also { verify(sink, atLeastOnce()).report(it.capture()) }
            .allValues

    /** Each distinct state in the order reported, repeats folded. */
    private fun changes(): List<SourceReport> = reports().fold(emptyList()) { seen, it -> if (seen.lastOrNull() == it) seen else seen + it }

    private fun pushed(count: Int = 1): List<List<BluetoothResult>> =
        argumentCaptor<List<BluetoothResult>>()
            .also { verify(sink, times(count)).push(it.capture()) }
            .allValues

    private fun takes() = whenever(sink.push(any())).thenReturn(SourceTally(1u, 0u, 0u, 0u))

    @Test
    fun `bluetooth pump reports waiting and never running when scan hears nothing`() =
        runTest {
            scans()
            pump()

            pass(600_000)

            assertEquals(listOf(SourceReport.WAITING), changes())
        }

    @Test
    fun `bluetooth pump reports running when first result arrives`() =
        runTest {
            scans()
            takes()
            pump()
            pass(3_000)
            assertEquals(listOf(SourceReport.WAITING), changes())

            hear(advert(ADDRESS_A, at(3_000)))
            pass(250)

            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `bluetooth pump pushes one batch every 250 ms when results stream`() =
        runTest {
            scans()
            takes()
            pump()

            hear(advert(ADDRESS_A, at(0)), advert(ADDRESS_B, at(0)))
            pass(100)
            hear(advert(ADDRESS_A, at(100)))
            pass(149)
            verify(sink, never()).push(any())
            pass(1)
            hear(advert(ADDRESS_B, at(250)))
            pass(500)

            assertEquals(
                listOf(listOf(ADDRESS_A, ADDRESS_B, ADDRESS_A), listOf(ADDRESS_B)),
                pushed(2).map { batch -> batch.map { it.address } },
            )
        }

    @Test
    fun `bluetooth pump stamps heard time from result age when pushing`() =
        runTest {
            scans()
            takes()
            pump()
            pass(1_000)

            // Heard 200 ms before the batch goes at 1,250 ms.
            hear(advert(ADDRESS_A, at(1_050)))
            pass(250)

            val sent = pushed().single().single()
            assertEquals(WALL_MS + 1_050, sent.heardAtMs)
            assertEquals(-70, sent.rssi)
            assertEquals(0x004C.toUShort(), sent.mfgrId)
            assertArrayEquals("kitchen".toByteArray(), sent.name)
        }

    @Test
    fun `bluetooth pump counts bonded device as heard and does not push it`() =
        runTest {
            scans()
            bonds(setOf(ADDRESS_A))
            takes()
            pump()

            hear(advert(ADDRESS_A.lowercase(), at(0)))
            pass(250)

            verify(sink, never()).push(any())
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())

            hear(advert(ADDRESS_A, at(250)), advert(ADDRESS_B, at(250)))
            pass(250)
            assertEquals(ADDRESS_B, pushed().single().single().address)
        }

    @Test
    fun `bluetooth pump restarts scan every 4 minutes and stays running`() =
        runTest {
            scans()
            takes()
            pump()

            hearFor(seconds = 500)

            assertEquals(listOf(0L, 240_000L, 480_000L), starts)
            assertEquals(listOf(240_000L, 480_000L), stops)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `bluetooth pump stays running when a short silence spans the restart`() =
        runTest {
            scans()
            takes()
            pump()
            hearFor(seconds = 230)

            pass(25_000)
            hearFor(seconds = 60)

            assertEquals(listOf(0L, 240_000L), starts)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `bluetooth pump counts silence across the restart when it reports waiting`() =
        runTest {
            scans()
            takes()
            pump()
            // The last batch goes at 229,250 ms.
            hearFor(seconds = 230)

            pass(29_249)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
            pass(1)

            assertEquals(listOf(0L, 240_000L), starts)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.WAITING), changes())
        }

    @Test
    fun `bluetooth pump reports waiting when scan goes silent for 30 s after results`() =
        runTest {
            scans()
            takes()
            pump()
            hear(advert(ADDRESS_A, at(0)))
            pass(250)

            pass(29_999)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
            pass(1)

            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.WAITING), changes())
            assertEquals(listOf(0L), starts)
        }

    @Test
    fun `bluetooth pump reports running again when results return after a silence`() =
        runTest {
            scans()
            takes()
            pump()
            hear(advert(ADDRESS_A, at(0)))
            pass(60_000)

            hear(advert(ADDRESS_A, at(60_000)))
            pass(250)

            assertEquals(
                listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.WAITING, SourceReport.RUNNING),
                changes(),
            )
            assertEquals(listOf(0L), starts)
        }

    @Test
    fun `bluetooth pump leaves device out from next batch when it is bonded during a scan`() =
        runTest {
            scans()
            takes()
            pump()
            hear(advert(ADDRESS_A, at(0)))
            pass(250)

            bonds(setOf(ADDRESS_A))
            hear(advert(ADDRESS_A, at(250)), advert(ADDRESS_B, at(250)))
            pass(250)

            assertEquals(listOf(listOf(ADDRESS_A), listOf(ADDRESS_B)), pushed(2).map { batch -> batch.map { it.address } })
            assertEquals(listOf(0L), starts)
        }

    @Test
    fun `bluetooth pump pushes nothing and reports waiting when bonded devices cannot be read`() =
        runTest {
            scans()
            takes()
            pump()
            hearFor(seconds = 1)
            assertEquals(SourceReport.RUNNING, reports().last())

            bonds(null)
            hearFor(seconds = 60)

            pushed(1)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.WAITING), changes())
        }

    @Test
    fun `bluetooth pump pushes and reports running when bonded devices can be read again`() =
        runTest {
            scans()
            takes()
            bonds(null)
            pump()
            hearFor(seconds = 60)
            verify(sink, never()).push(any())
            assertEquals(listOf(SourceReport.WAITING), changes())

            bonds(setOf(ADDRESS_A))
            hear(advert(ADDRESS_A, at(60_000)), advert(ADDRESS_B, at(60_000)))
            pass(250)

            assertEquals(ADDRESS_B, pushed().single().single().address)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `bluetooth pump holds next start for 30 s when bluetooth is switched off and on`() =
        runTest {
            scans()
            takes()
            pump()
            hear(advert(ADDRESS_A, at(0)))
            pass(5_000)

            bluetoothOn.value = false
            runCurrent()
            assertEquals(listOf(5_000L), stops)
            pass(5_000)
            bluetoothOn.value = true
            pass(19_999)
            assertEquals(listOf(0L), starts)
            pass(1)

            assertEquals(listOf(0L, 30_000L), starts)
            assertEquals(
                listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.RADIO_OFF, SourceReport.WAITING),
                changes(),
            )
        }

    @Test
    fun `bluetooth pump holds next start for 30 s when one capture follows another`() =
        runTest {
            scans()
            pump()
            pass(10_000)

            wanted.value = false
            pass(1_000)
            wanted.value = true
            pass(18_999)
            assertEquals(listOf(0L), starts)
            pass(1)

            assertEquals(listOf(0L, 30_000L), starts)
            assertEquals(listOf(SourceReport.WAITING, SourceReport.OFF, SourceReport.WAITING), changes())
        }

    @Test
    fun `bluetooth pump starts at once when last start is over 30 s old`() =
        runTest {
            scans()
            pump()
            pass(10_000)
            wanted.value = false
            pass(50_000)

            wanted.value = true
            runCurrent()

            assertEquals(listOf(0L, 60_000L), starts)
        }

    @ParameterizedTest
    @CsvSource("true, WAITING", "false, RADIO_OFF")
    fun `bluetooth pump reports failure and tries again after 30 s when scan fails`(
        tooOften: Boolean,
        state: SourceReport,
    ) = runTest {
        val tries = ArrayDeque(listOf(flowOf(BluetoothScanEvent.Failed(tooOften)), events))
        scansGive { tries.removeFirst() }
        takes()
        pump()

        pass(29_999)
        assertEquals(listOf(0L), starts)
        assertEquals(state, reports().last())
        pass(1)
        assertEquals(listOf(0L, 30_000L), starts)
        hear(advert(ADDRESS_A, at(30_000)))
        pass(250)

        assertEquals(SourceReport.RUNNING, reports().last())
    }

    @Test
    fun `bluetooth pump gives running up when scan ends under it`() =
        runTest {
            scans()
            takes()
            pump()
            hear(advert(ADDRESS_A, at(0)))
            pass(250)

            hear(advert(ADDRESS_B, at(250)))
            events.tryEmit(BluetoothScanEvent.Failed(tooOften = false))
            pass(250)

            // What it heard before it failed is pushed all the same.
            assertEquals(listOf(ADDRESS_A, ADDRESS_B), pushed(2).map { it.single().address })
            assertEquals(listOf(SourceReport.WAITING, SourceReport.RUNNING, SourceReport.RADIO_OFF), changes())
        }

    @Test
    fun `bluetooth pump reports radio off when location services are off`() =
        runTest {
            scanningFollowsWanted()
            whenever(scanner.hasBluetooth).thenReturn(true)
            whenever(scanner.locationEnabled()).thenReturn(flowOf(false))
            whenever(scanner.bluetoothOn()).thenReturn(bluetoothOn)
            pump()

            assertEquals(listOf(SourceReport.RADIO_OFF), changes())
            verify(scanner, never()).scan(any())
        }

    @ParameterizedTest
    @MethodSource("refusals")
    fun `bluetooth pump reports refused when bluetooth or precise location is not granted`(state: PermissionState) =
        runTest {
            scanningFollowsWanted()
            granted.value = state
            whenever(scanner.hasBluetooth).thenReturn(true)
            whenever(scanner.locationEnabled()).thenReturn(flowOf(true))
            whenever(scanner.bluetoothOn()).thenReturn(bluetoothOn)
            pump()

            assertEquals(listOf(SourceReport.REFUSED), changes())
            verify(scanner, never()).scan(any())
        }

    @Test
    fun `bluetooth pump reports absent when phone has no bluetooth`() =
        runTest {
            scanningFollowsWanted()
            whenever(scanner.hasBluetooth).thenReturn(false)
            pump()

            assertEquals(listOf(SourceReport.ABSENT), changes())
            verify(scanner, never()).scan(any())
        }

    @Test
    fun `bluetooth pump reports off and starts no scan when capture does not want scanning`() =
        runTest {
            wanted.value = false
            scanningFollowsWanted()
            pump()
            pass(60_000)

            assertEquals(listOf(SourceReport.OFF), reports())
            verify(scanner, never()).scan(any())
        }

    @Test
    fun `bluetooth pump stops scan and reports off when capture ends`() =
        runTest {
            scans()
            pump()
            pass(1_000)

            wanted.value = false
            pass(600_000)

            assertEquals(listOf(1_000L), stops)
            assertEquals(listOf(0L), starts)
            assertEquals(SourceReport.OFF, reports().last())
        }

    @Test
    fun `bluetooth pump reports state again each interval when nothing changes`() =
        runTest {
            scans()
            pump()

            pass(REPORT_EVERY * 4_000)

            // At 0, 5, 10, 15 and 20 s.
            assertEquals(List(5) { SourceReport.WAITING }, reports())
        }

    @Test
    fun `bluetooth pump logs counts and no address or name when benched`() =
        runTest {
            scans()
            bonds(setOf(ADDRESS_A))
            whenever(sink.push(any())).thenReturn(SourceTally(taken = 2u, stale = 1u, full = 0u, invalid = 0u))
            whenever(scanner.dropped()).thenReturn(7L, 9L)
            pump(bench = { lines += it() })
            hear(advert(ADDRESS_A, at(0)), advert(ADDRESS_B, at(150)), advert(ADDRESS_B, at(200)), advert(ADDRESS_C, at(240)))

            pass(10_000)

            assertEquals(
                "bt span_ms=10000 results=4 advertisers=3 age_p50=50.0 age_p95=100.0 age_max=250.0" +
                    " pushed=3 taken=2 stale=1 full=0 invalid=0 bonded=1 dropped=2 starts=1 mode=balanced",
                lines.single(),
            )
            assertFalse(lines.single().contains(Regex("(?i)5e:10|kitchen")))
        }

    @Test
    fun `bluetooth pump counts no result as bonded when bonded devices cannot be read`() =
        runTest {
            scans()
            bonds(null)
            pump(bench = { lines += it() })
            hear(advert(ADDRESS_A, at(0)), advert(ADDRESS_B, at(0)))

            pass(10_000)

            assertTrue(lines.single().contains(" results=2 "))
            assertTrue(lines.single().contains(" pushed=0 "))
            assertTrue(lines.single().contains(" bonded=0 "))
        }

    private companion object {
        const val WALL_MS = 1_700_000_000_000L
        const val BOOT_US = 3_000_000_000L
        const val REPORT_EVERY = 5L

        // Locally administered, so they name no real device.
        const val ADDRESS_A = "02:00:5E:10:44:C0"
        const val ADDRESS_B = "02:00:5E:10:44:C1"
        const val ADDRESS_C = "02:00:5E:10:44:C2"

        /** The elapsed clock, in microseconds, [ms] after the pump started. */
        fun at(ms: Long) = BOOT_US + ms * 1_000

        fun advert(
            address: String,
            atMicros: Long,
        ) = PlatformAdvert(
            address = address,
            name = "kitchen".toByteArray(),
            companyId = 0x004C.toUShort(),
            rssi = -70,
            timestampMicros = atMicros,
        )

        @JvmStatic
        fun refusals(): List<PermissionState> =
            listOf(
                PermissionState(Grant.Denied, Grant.Granted, Grant.Granted),
                PermissionState(Grant.NotAsked, Grant.Granted, Grant.Granted),
                PermissionState(Grant.Granted, Grant.DeniedForGood, Grant.Granted),
                PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true),
            )
    }
}
