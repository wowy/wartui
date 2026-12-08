package racing.deadbear.wartui.ui.scan

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.scanModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.FixWaitModel
import racing.deadbear.wartui.core.ScanIntent
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.SummaryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.WartuiIntent

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class ScanViewModelTest {
    @Mock private lateinit var core: AppCore

    private val idle = appModel(stage = Stage.IDLE, scan = scanModel().copy(canStart = null))

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(StandardTestDispatcher())
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun viewModel(model: AppModel): ScanViewModel {
        whenever(core.models).thenReturn(MutableStateFlow(model))
        return ScanViewModel(core, utcOffsetS = { OFFSET_S })
    }

    @Test
    fun `scan view model sends start with bluetooth when wifi bt is tapped`() =
        runTest {
            viewModel(idle).startWifiBt()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = true, utcOffsetS = OFFSET_S)))
        }

    @Test
    fun `scan view model sends start without bluetooth when wifi is tapped`() =
        runTest {
            viewModel(idle).startWifi()

            verify(core).send(WartuiIntent.Scan(ScanIntent.Start(bluetooth = false, utcOffsetS = OFFSET_S)))
        }

    @Test
    fun `scan view model locks start when model says why`() =
        runTest {
            val why = TextLine("no node is ready", Tone.WARNING)
            val scan = scanModel().copy(canStart = why)
            val model = viewModel(appModel(stage = Stage.IDLE, scan = scan))
            advanceUntilIdle()

            assertEquals(ScanUiState.Idle(scan.headline, scan.position, startLock = why), model.uiState.value)
        }

    @Test
    fun `scan view model shows fix wait when model awaits fix`() =
        runTest {
            val line = TextLine("no fix from the phone yet", Tone.WARNING)
            val scan = scanModel().copy(fixWait = FixWaitModel(line, waitedS = 12UL))
            val model = viewModel(appModel(stage = Stage.WAITING_FOR_FIX, scan = scan))
            advanceUntilIdle()

            assertEquals(ScanUiState.FixWait(line, 12UL, confirmingStop = false), model.uiState.value)
        }

    @Test
    fun `scan view model sends stop only when confirmed`() =
        runTest {
            val model = viewModel(appModel(stage = Stage.SCANNING))

            model.stop()
            advanceUntilIdle()
            verify(core, never()).send(any())
            assertEquals(true, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)

            model.confirmStop()
            advanceUntilIdle()
            verify(core).send(WartuiIntent.Scan(ScanIntent.Stop))
            assertEquals(false, (model.uiState.value as? ScanUiState.Scanning)?.confirmingStop)
        }

    @Test
    fun `scan view model shows summary when stage is summary`() =
        runTest {
            val summary = SummaryModel(file = "capture.db", written = 120UL, dropped = 3UL)
            val scan = scanModel().copy(summary = summary)
            val model = viewModel(appModel(stage = Stage.SUMMARY, scan = scan))
            advanceUntilIdle()

            assertEquals(ScanUiState.Summary("capture.db", 120UL, 3UL), model.uiState.value)
        }

    private companion object {
        const val OFFSET_S = 3600
    }
}
