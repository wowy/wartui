package racing.deadbear.wartui.source

import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.awaitCancellation
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceTimeBy
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.EnumSource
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
import racing.deadbear.wartui.core.CellResult
import racing.deadbear.wartui.core.CellTech
import racing.deadbear.wartui.core.SourceReport
import racing.deadbear.wartui.core.SourceTally
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState
import kotlin.time.Duration.Companion.seconds

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class CellPumpTest {
    @Mock private lateinit var scanner: CellScanner

    @Mock private lateinit var sink: CellSink

    /** Whether the capture wants the radio asked. */
    private val wanted = MutableStateFlow(true)

    private val granted = MutableStateFlow(PermissionState(Grant.Granted, Grant.Granted, Grant.Granted))

    private val airplane = MutableStateFlow(false)

    private val locationOn = MutableStateFlow(true)

    /** When each request was made, in milliseconds after the pump started. */
    private val asked = mutableListOf<Long>()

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

    /** A cellular radio that [airplane] and [locationOn] switch off. */
    private fun radio() {
        scanningFollowsWanted()
        whenever(scanner.hasCellular).thenReturn(true)
        whenever(scanner.airplaneMode()).thenReturn(airplane)
        whenever(scanner.locationEnabled()).thenReturn(locationOn)
    }

    /** Requests answered by [answer], each noted in [asked]. */
    private fun TestScope.answers(answer: suspend () -> CellAnswer) {
        radio()
        scanner.stub {
            onBlocking { request() } doSuspendableAnswer {
                asked += testScheduler.currentTime
                answer()
            }
        }
    }

    private fun TestScope.pump(bench: BenchLog = NoBenchLog) {
        CellPump(
            scanner = scanner,
            sink = sink,
            permissions = granted,
            wallNow = { WALL_MS + testScheduler.currentTime },
            elapsedNowMs = { BOOT_MS + testScheduler.currentTime },
            bench = bench,
            pacing = CellPacing(reportEvery = REPORT_EVERY.seconds),
            scope = backgroundScope,
        )
        runCurrent()
    }

    private fun TestScope.pass(ms: Long) {
        advanceTimeBy(ms)
        runCurrent()
    }

    private fun reports(): List<SourceReport> =
        argumentCaptor<SourceReport>()
            .also { verify(sink, atLeastOnce()).report(it.capture()) }
            .allValues

    /** Each distinct state in the order reported, repeats folded. */
    private fun changes(): List<SourceReport> = reports().fold(emptyList()) { seen, it -> if (seen.lastOrNull() == it) seen else seen + it }

    private fun pushed(count: Int = 1): List<List<CellResult>> =
        argumentCaptor<List<CellResult>>()
            .also { verify(sink, times(count)).push(it.capture()) }
            .allValues

    private fun takes() = whenever(sink.push(any())).thenReturn(SourceTally(1u, 0u, 0u, 0u))

    @Test
    fun `cell pump asks every 2 s when requests are answered at once`() =
        runTest {
            answers { heard() }
            pump()

            pass(6_000)

            assertEquals(listOf(0L, 2_000L, 4_000L, 6_000L), asked)
        }

    @Test
    fun `cell pump makes one request at a time when an answer takes longer than its pace`() =
        runTest {
            answers {
                delay(3_000)
                heard()
            }
            pump()

            pass(6_000)

            assertEquals(listOf(0L, 3_000L, 6_000L), asked)
        }

    @Test
    fun `cell pump does not push cell again when its stamp was already pushed`() =
        runTest {
            takes()
            // Android gives its last cells again while the modem has no newer ones.
            val script =
                ArrayDeque(
                    listOf(
                        heard(cell(CELL_A, at(0))),
                        heard(cell(CELL_A, at(0))),
                        heard(cell(CELL_A, at(0)), cell(CELL_B, at(0))),
                        heard(cell(CELL_A, at(5_500)), cell(CELL_B, at(0))),
                    ),
                )
            answers { script.removeFirst() }
            pump()

            pass(6_000)

            assertEquals(listOf(listOf(CELL_A), listOf(CELL_B), listOf(CELL_A)), pushed(3).map { batch -> batch.map { it.cellId } })
        }

    @Test
    fun `cell pump does not push cell again when an answer between came back empty`() =
        runTest {
            takes()
            val script = ArrayDeque(listOf(heard(cell(CELL_A, at(0))), heard(), heard(cell(CELL_A, at(0)))))
            answers { script.removeFirst() }
            pump()

            pass(4_000)

            assertEquals(CELL_A, pushed().single().single().cellId)
        }

    @Test
    fun `cell pump does not push cell again when airplane mode goes on and off`() =
        runTest {
            takes()
            answers { heard(cell(CELL_A, at(0))) }
            pump()

            airplane.value = true
            pass(1_000)
            airplane.value = false
            pass(1_000)

            pushed()
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.RADIO_OFF, SourceReport.RUNNING), changes())
        }

    @Test
    fun `cell pump does not push cell when stamped before scanning started`() =
        runTest {
            answers { heard(cell(CELL_A, at(0) - 1)) }
            pump()

            pass(4_000)

            verify(sink, never()).push(any())
        }

    @Test
    fun `cell pump stamps heard time from result age when pushing`() =
        runTest {
            takes()
            answers {
                delay(1_500)
                heard(cell(CELL_A, at(300)))
            }
            pump()

            pass(1_500)

            // Heard 1.2 s before it arrived.
            val expected = CellResult(CellTech.LTE, "001", "01", 1234L, CELL_A, 1850u, OPERATOR, -97, WALL_MS + 300)
            assertEquals(expected, pushed().single().single())
        }

    @Test
    fun `cell pump pushes cell when it has aged past the feed's limit`() =
        runTest {
            takes()
            val script = ArrayDeque(listOf(heard(), heard(), heard(), heard(), heard(cell(CELL_A, at(1_000)))))
            answers { script.removeFirst() }
            pump()

            pass(8_000)

            assertEquals(WALL_MS + 1_000, pushed().single().single().heardAtMs)
        }

    @Test
    fun `cell pump reports running when answers hold no cells`() =
        runTest {
            answers { heard() }
            pump()

            pass(60_000)

            assertEquals(listOf(SourceReport.RUNNING), changes())
        }

    @ParameterizedTest
    @EnumSource(CellFailure::class)
    fun `cell pump reports waiting once requests have failed for 10 s when none is answered`(why: CellFailure) =
        runTest {
            answers { CellAnswer.Failed(why) }
            pump()

            pass(9_999)
            assertEquals(listOf(SourceReport.RUNNING), changes())
            pass(1)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING), changes())
        }

    @Test
    fun `cell pump reports running again when a request is answered after waiting`() =
        runTest {
            answers { if (testScheduler.currentTime < 14_000) CellAnswer.Failed(CellFailure.Modem) else heard() }
            pump()

            pass(13_999)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING), changes())
            pass(1)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING, SourceReport.RUNNING), changes())
        }

    @Test
    fun `cell pump stays running when failures come between answers`() =
        runTest {
            answers { if (testScheduler.currentTime % 8_000 == 0L) heard() else CellAnswer.Failed(CellFailure.Timeout) }
            pump()

            pass(60_000)

            assertEquals(listOf(SourceReport.RUNNING), changes())
        }

    @Test
    fun `cell pump asks again after 5 s and reports waiting when requests are never answered`() =
        runTest {
            answers { awaitCancellation() }
            pump(bench = { lines += it() })

            pass(10_000)

            assertEquals(listOf(0L, 5_000L, 10_000L), asked)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.WAITING), changes())
            assertEquals(List(2) { "cell answer_ms=- result=unanswered gap_ms=-" }, lines)
        }

    @Test
    fun `cell pump reports radio off and asks nothing when airplane mode is on`() =
        runTest {
            airplane.value = true
            radio()
            pump()
            pass(4_000)

            assertEquals(listOf(SourceReport.RADIO_OFF), changes())
            verify(scanner, never()).request()
        }

    @Test
    fun `cell pump reports radio off and asks nothing when location services are off`() =
        runTest {
            locationOn.value = false
            radio()
            pump()
            pass(4_000)

            assertEquals(listOf(SourceReport.RADIO_OFF), changes())
            verify(scanner, never()).request()
        }

    @ParameterizedTest
    @MethodSource("refusals")
    fun `cell pump reports refused and asks nothing when precise location is not granted`(state: PermissionState) =
        runTest {
            granted.value = state
            radio()
            pump()
            pass(4_000)

            assertEquals(listOf(SourceReport.REFUSED), changes())
            verify(scanner, never()).request()
        }

    @Test
    fun `cell pump starts asking when precise location is granted during a capture`() =
        runTest {
            granted.value = PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true)
            answers { heard() }
            pump()

            granted.value = PermissionState(Grant.Granted, Grant.Granted, Grant.Granted)
            runCurrent()

            assertEquals(listOf(SourceReport.REFUSED, SourceReport.RUNNING), changes())
            assertEquals(listOf(0L), asked)
        }

    @Test
    fun `cell pump reports absent and asks nothing when phone has no cellular radio`() =
        runTest {
            scanningFollowsWanted()
            whenever(scanner.hasCellular).thenReturn(false)
            pump()
            pass(4_000)

            assertEquals(listOf(SourceReport.ABSENT), changes())
            verify(scanner, never()).request()
        }

    @Test
    fun `cell pump reports off and asks nothing when capture does not want scanning`() =
        runTest {
            wanted.value = false
            scanningFollowsWanted()
            pump()
            pass(60_000)

            assertEquals(listOf(SourceReport.OFF), reports())
            verify(scanner, never()).request()
        }

    @Test
    fun `cell pump pushes nothing more when capture ends with a request outstanding`() =
        runTest {
            answers {
                delay(1_000)
                heard(cell(CELL_A, at(0)))
            }
            pump()
            pass(500)

            wanted.value = false
            pass(60_000)

            verify(sink, never()).push(any())
            assertEquals(listOf(0L), asked)
            assertEquals(listOf(SourceReport.RUNNING, SourceReport.OFF), changes())
        }

    @Test
    fun `cell pump reports state again each interval when nothing changes`() =
        runTest {
            answers { heard() }
            pump()

            pass(REPORT_EVERY * 4_000)

            // At 0, 5, 10, 15 and 20 s.
            assertEquals(List(5) { SourceReport.RUNNING }, reports())
        }

    @Test
    fun `cell pump logs counts and no identity when benched`() =
        runTest {
            whenever(sink.push(any())).thenReturn(SourceTally(taken = 2u, stale = 0u, full = 0u, invalid = 1u))
            val script =
                ArrayDeque(
                    listOf(
                        heard(cell(CELL_A, at(0))),
                        CellAnswer.Failed(CellFailure.Modem),
                        heard(
                            cell(CELL_A, at(0)),
                            cell(CELL_A, at(3_900)),
                            cell(CELL_B, at(3_000), registered = false),
                            cell(Int.MAX_VALUE.toLong(), at(3_800), registered = false),
                            cell(WIDE_NCI, at(3_500), tech = CellTech.NR),
                        ),
                    ),
                )
            answers {
                delay(40)
                script.removeFirst()
            }
            pump(bench = { lines += it() })

            pass(4_040)

            assertEquals(
                listOf(
                    "cell answer_ms=40.0 result=ok gap_ms=- cells=1 new=1" +
                        " age_min=40.0 age_p50=40.0 age_p95=40.0 age_max=40.0" +
                        " gsm_reg=0 gsm_reg_full=0 gsm_nbr=0 gsm_nbr_full=0 wcdma_reg=0 wcdma_reg_full=0 wcdma_nbr=0 wcdma_nbr_full=0" +
                        " lte_reg=1 lte_reg_full=1 lte_nbr=0 lte_nbr_full=0 nr_reg=0 nr_reg_full=0 nr_nbr=0 nr_nbr_full=0" +
                        " taken=2 stale=0 invalid=1",
                    "cell answer_ms=40.0 result=modem gap_ms=2000.0",
                    "cell answer_ms=40.0 result=ok gap_ms=4000.0 cells=5 new=4" +
                        " age_min=140.0 age_p50=240.0 age_p95=540.0 age_max=1040.0" +
                        " gsm_reg=0 gsm_reg_full=0 gsm_nbr=0 gsm_nbr_full=0 wcdma_reg=0 wcdma_reg_full=0 wcdma_nbr=0 wcdma_nbr_full=0" +
                        " lte_reg=2 lte_reg_full=2 lte_nbr=2 lte_nbr_full=1 nr_reg=1 nr_reg_full=1 nr_nbr=0 nr_nbr_full=0" +
                        " taken=2 stale=0 invalid=1",
                ),
                lines,
            )
            // Neither code, the area, a cell ID, the channel, the operator nor a signal.
            val identity = Regex("=(001|01|1234|$CELL_A|$CELL_B|$WIDE_NCI|1850|-97)\\b|$OPERATOR")
            lines.forEach { assertFalse(it.contains(identity), it) }
        }

    private companion object {
        const val WALL_MS = 1_700_000_000_000L
        const val BOOT_MS = 3_000_000L
        const val REPORT_EVERY = 5L

        // Invented, on the test network.
        const val CELL_A = 56789L
        const val CELL_B = 67890L
        const val WIDE_NCI = 68_719_476_000L
        const val OPERATOR = "Test Network"

        /** The elapsed clock [ms] after the pump started. */
        fun at(ms: Long) = BOOT_MS + ms

        fun heard(vararg cells: PlatformCell): CellAnswer = CellAnswer.Heard(cells.toList())

        fun cell(
            cellId: Long,
            atMs: Long,
            tech: CellTech = CellTech.LTE,
            registered: Boolean = true,
        ) = PlatformCell(
            tech = tech,
            registered = registered,
            mcc = "001",
            mnc = "01",
            area = 1234L,
            cellId = cellId,
            channel = 1850,
            operator = OPERATOR,
            dbm = -97,
            timestampMs = atMs,
        )

        @JvmStatic
        fun refusals(): List<PermissionState> =
            listOf(
                PermissionState(Grant.Granted, Grant.DeniedForGood, Grant.Granted),
                PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true),
                PermissionState(Grant.Granted, Grant.NotAsked, Grant.Granted),
            )
    }
}
