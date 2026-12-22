package racing.deadbear.wartui.ui.captures

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertInstanceOf
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.allowed
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.captureCard
import racing.deadbear.wartui.appcore.capturesModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.CapturesIntent
import racing.deadbear.wartui.core.DeleteWhat
import racing.deadbear.wartui.core.JobModel
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.ShareTo
import racing.deadbear.wartui.core.ShareWhat
import racing.deadbear.wartui.core.SiteSummary
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.UploadWhich
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.files.FileLauncher
import racing.deadbear.wartui.platform.files.SaveResult
import racing.deadbear.wartui.platform.files.SharedFiles

/**
 * The Captures tab's ViewModel over a mocked app core and file launcher. No test reaches a site:
 * an upload's yes is an intent to the mock, which sends nothing anywhere.
 */
@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class CapturesViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var files: FileLauncher

    private val dispatcher = StandardTestDispatcher()

    private val models = MutableStateFlow(appModel())

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.viewModel(model: AppModel = listed()): CapturesViewModel {
        models.value = model
        whenever(core.models).thenReturn(models)
        return CapturesViewModel(core, files).also { advanceUntilIdle() }
    }

    private fun TestScope.publish(model: AppModel) {
        models.value = model
        advanceUntilIdle()
    }

    private fun listed(
        rows: List<CaptureCard> = listOf(first, second),
        job: JobModel? = null,
    ) = appModel(captures = capturesModel(rows = rows, job = job))

    private fun sent(intent: CapturesIntent) = verify(core).send(WartuiIntent.Captures(intent))

    private fun notSent(intent: CapturesIntent) = verify(core, never()).send(WartuiIntent.Captures(intent))

    private fun CapturesViewModel.loaded() = assertInstanceOf(CapturesUiState.Loaded::class.java, uiState.value)

    private val running = TextLine("capture running", Tone.HINT)

    private val first = captureCard("wartui-2026-12-07-180211.db", started = "2026-12-07 18:02")

    private val second = captureCard("wartui-2026-12-06-091400.db", started = "2026-12-06 09:14")

    private val deleteAsked = JobModel.DeleteConfirm(ticket = 3UL, line = TextLine("delete 1 capture and its export?", Tone.WARNING))

    private val uploadAsked =
        JobModel.UploadConfirm(
            ticket = 4UL,
            sites = listOf(SiteSummary(null, TextLine("WDGWars", Tone.TEXT), listOf(TextLine("1,204 rows", Tone.TEXT)), true)),
            notes = emptyList(),
        )

    private fun shareReady(
        ticket: ULong,
        to: ShareTo = ShareTo.SHARE,
    ) = JobModel.ShareReady(
        ticket = ticket,
        to = to,
        paths = listOf("/data/captures/a.csv.gz", "/data/captures/a-2.csv.gz"),
        mime = "application/gzip",
    )

    @Test
    fun `captures view model sends refresh when tab opens`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.opened()

            sent(CapturesIntent.Refresh)
        }

    @Test
    fun `captures view model expands one row at a time`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.toggle(first.capture)
            advanceUntilIdle()
            assertEquals(listOf(true, false), captures.loaded().rows.map { it.expanded })

            captures.toggle(second.capture)
            advanceUntilIdle()
            assertEquals(listOf(false, true), captures.loaded().rows.map { it.expanded })

            captures.toggle(second.capture)
            advanceUntilIdle()
            assertEquals(listOf(false, false), captures.loaded().rows.map { it.expanded })
        }

    @Test
    fun `captures view model shows reason when locked action is tapped`() =
        runTest(dispatcher) {
            val locked = first.copy(running = true, can = allowed(delete = running, shareDatabase = running))
            val captures = viewModel(listed(listOf(locked, second)))

            captures.toggle(locked.capture)
            captures.delete(locked.capture)
            advanceUntilIdle()

            assertEquals(
                running,
                captures
                    .loaded()
                    .rows
                    .first()
                    .lock,
            )
            assertNull(captures.loaded().rows[1].lock)
            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model clears shown reason when share is asked`() =
        runTest(dispatcher) {
            val locked = first.copy(running = true, can = allowed(delete = running))
            val captures = viewModel(listed(listOf(locked, second)))

            captures.delete(locked.capture)
            advanceUntilIdle()
            assertEquals(running, captures.loaded().rows[0].lock)

            captures.askShare(second.capture, ShareTo.SHARE)
            advanceUntilIdle()

            assertEquals(listOf(null, null), captures.loaded().rows.map { it.lock })
            assertInstanceOf(CapturesSheet.ShareWhat::class.java, captures.loaded().sheet)
        }

    @Test
    fun `captures view model sends confirm delete with ticket when delete is approved`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.delete(first.capture)
            publish(listed(job = deleteAsked))
            assertEquals(CapturesSheet.Delete(3UL, deleteAsked.line), captures.loaded().sheet)
            captures.confirmDelete(3UL)

            sent(CapturesIntent.Delete(DeleteWhat.Capture(first.capture)))
            sent(CapturesIntent.ConfirmDelete(3UL))
        }

    @Test
    fun `captures view model sends nothing when delete is approved with a stale ticket`() =
        runTest(dispatcher) {
            // The sheet was drawn with ticket 2; the model has asked again since.
            val captures = viewModel(listed(job = deleteAsked))

            captures.confirmDelete(2UL)
            publish(listed())
            captures.confirmDelete(3UL)

            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model sends cancel delete when sheet is dismissed`() =
        runTest(dispatcher) {
            val captures = viewModel(listed(job = deleteAsked))

            captures.cancelDelete()

            sent(CapturesIntent.CancelDelete)
            notSent(CapturesIntent.ConfirmDelete(3UL))
        }

    @Test
    fun `captures view model sends all exports when bulk delete of exports is picked`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.askBulkDelete()
            advanceUntilIdle()
            assertEquals(CapturesSheet.BulkDelete, captures.loaded().sheet)

            captures.bulkDelete(BulkDelete.AllExports)
            advanceUntilIdle()

            sent(CapturesIntent.Delete(DeleteWhat.AllExports))
            notSent(CapturesIntent.Delete(DeleteWhat.Everything))
            assertNull(captures.loaded().sheet)
        }

    @Test
    fun `captures view model shows failure line when job failed`() =
        runTest(dispatcher) {
            val failed = TextLine("export failed: the disk is full", Tone.FAULT)
            val captures = viewModel(listed(job = JobModel.Failed(failed)))

            assertEquals(JobLine.Ended(failed), captures.loaded().jobLine)

            captures.dismissJob()
            sent(CapturesIntent.DismissJob)
        }

    @Test
    fun `captures view model sends prepare for all new when upload all is tapped`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.uploadAllNew()

            sent(CapturesIntent.PrepareUpload(UploadWhich.AllNew))
        }

    @Test
    fun `captures view model sends confirm with ticket when upload is approved`() =
        runTest(dispatcher) {
            val captures = viewModel()

            captures.upload(first.capture)
            publish(listed(job = uploadAsked))
            val sheet = assertInstanceOf(CapturesSheet.Upload::class.java, captures.loaded().sheet)
            val confirm = assertInstanceOf(UploadStage.UploadConfirm::class.java, sheet.stage)
            captures.confirmUpload(confirm.ticket)

            sent(CapturesIntent.PrepareUpload(UploadWhich.One(first.capture)))
            sent(CapturesIntent.ConfirmUpload(4UL))
        }

    @Test
    fun `captures view model only prepares and says so when upload is open`() =
        runTest(dispatcher) {
            val captures = viewModel()

            assertTrue(captures.upload(first.capture))

            val sent = argumentCaptor<WartuiIntent>()
            verify(core).send(sent.capture())
            assertEquals(listOf(WartuiIntent.Captures(CapturesIntent.PrepareUpload(UploadWhich.One(first.capture)))), sent.allValues)
        }

    @Test
    fun `captures view model sends nothing and says so when upload is locked or unlisted`() =
        runTest(dispatcher) {
            val testData = TextLine("test data", Tone.HINT)
            val locked = first.copy(testData = true, can = allowed(upload = testData))
            val captures = viewModel(listed(listOf(locked, second)))

            assertFalse(captures.upload(locked.capture))
            advanceUntilIdle()
            assertEquals(testData, captures.loaded().rows[0].lock)
            assertFalse(captures.upload("gone.db"))

            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model sends nothing and shows lock when upload is tapped on running capture`() =
        runTest(dispatcher) {
            val locked = first.copy(running = true, can = allowed(upload = running))
            val captures = viewModel(listed(listOf(locked, second)))

            assertFalse(captures.upload(locked.capture))
            advanceUntilIdle()

            assertEquals(running, captures.loaded().rows[0].lock)
            assertNull(captures.loaded().rows[1].lock)
            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model sends no confirm when sheet is restored`() =
        runTest(dispatcher) {
            // A ViewModel built over a model already asking, as after a rotation or process death.
            val captures = viewModel(listed(job = uploadAsked))

            val sheet = assertInstanceOf(CapturesSheet.Upload::class.java, captures.loaded().sheet)
            assertInstanceOf(UploadStage.UploadConfirm::class.java, sheet.stage)
            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model sends no confirm when upload ticket is stale`() =
        runTest(dispatcher) {
            val captures = viewModel(listed(job = uploadAsked))

            captures.confirmUpload(3UL)
            publish(listed(job = JobModel.UploadPreparing(1u)))
            captures.confirmUpload(4UL)

            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model offers settings when upload needs keys`() =
        runTest(dispatcher) {
            val lines = listOf(TextLine("no API key: set one in Settings", Tone.WARNING))
            val captures = viewModel(listed(job = JobModel.UploadRefused(lines, needsKeys = true)))

            assertEquals(CapturesSheet.Upload(UploadStage.UploadRefused(lines, needsKeys = true)), captures.loaded().sheet)
        }

    @Test
    fun `captures view model hands paths to launcher when share is ready`() =
        runTest(dispatcher) {
            whenever { files.share(any()) }.thenReturn(true)
            val captures = viewModel()

            publish(listed(job = shareReady(5UL)))

            verifyBlocking(files) { share(SharedFiles(listOf("/data/captures/a.csv.gz", "/data/captures/a-2.csv.gz"), "application/gzip")) }
            sent(CapturesIntent.DismissJob)
            assertNull(captures.loaded().jobLine)
        }

    @Test
    fun `captures view model saves when share was asked for save`() =
        runTest(dispatcher) {
            whenever { files.save(any()) }.thenReturn(SaveResult.Saved(2))
            val captures = viewModel()

            publish(listed(job = shareReady(6UL, ShareTo.SAVE)))

            verifyBlocking(files) { save(SharedFiles(listOf("/data/captures/a.csv.gz", "/data/captures/a-2.csv.gz"), "application/gzip")) }
            verifyBlocking(files, never()) { share(any()) }
            // No PrepareShare from this ViewModel named the capture, so the line goes over the list.
            assertEquals(JobLine.Told(Handed.Saved(2)), captures.loaded().jobLine)
        }

    @Test
    fun `captures view model launches share once per ticket`() =
        runTest(dispatcher) {
            whenever { files.share(any()) }.thenReturn(true)
            val captures = viewModel()

            publish(listed(job = shareReady(7UL)))
            publish(listed())
            publish(listed(job = shareReady(7UL)))
            verifyBlocking(files, times(1)) { share(any()) }

            publish(listed(job = shareReady(8UL)))
            verifyBlocking(files, times(2)) { share(any()) }
            verify(core, times(2)).send(WartuiIntent.Captures(CapturesIntent.DismissJob))
            assertNull(captures.loaded().jobLine)
        }

    @Test
    fun `captures view model opens map when map is tapped`() =
        runTest(dispatcher) {
            val unreadable = TextLine("unreadable", Tone.HINT)
            val locked = second.copy(can = allowed(map = unreadable))
            val captures = viewModel(listed(listOf(first, locked)))

            assertTrue(captures.map(first.capture))
            assertFalse(captures.map(locked.capture))
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.Show(first.capture)))
            verify(core, never()).send(WartuiIntent.Map(MapIntent.Show(locked.capture)))
            assertEquals(unreadable, captures.loaded().rows[1].lock)
        }

    @Test
    fun `captures view model locks share choice by its own can entry`() =
        runTest(dispatcher) {
            val locked = first.copy(running = true, can = allowed(shareDatabase = running))
            val captures = viewModel(listed(listOf(locked, second)))

            captures.askShare(locked.capture, ShareTo.SAVE)
            captures.share(ShareWhat.DATABASE)
            advanceUntilIdle()

            val sheet = assertInstanceOf(CapturesSheet.ShareWhat::class.java, captures.loaded().sheet)
            assertEquals(running, sheet.databaseLock)
            assertNull(sheet.exportLock)
            assertEquals(running, sheet.shown)
            verify(core, never()).send(any())

            captures.share(ShareWhat.EXPORT)
            advanceUntilIdle()

            sent(CapturesIntent.PrepareShare(locked.capture, ShareWhat.EXPORT, ShareTo.SAVE))
            assertNull(captures.loaded().sheet)
        }

    @Test
    fun `captures view model draws exported job in the row of its capture`() =
        runTest(dispatcher) {
            val counts = TextLine("48,211 sightings 31,002 deduped in 1 file", Tone.OK)
            val exported = JobModel.Exported(second.capture, listOf("/data/captures/b.csv.gz"), counts)
            val captures = viewModel(listed(job = exported))

            assertEquals(listOf(null, RowJob.Exported(counts)), captures.loaded().rows.map { it.job })
            assertNull(captures.loaded().jobLine)
        }

    @Test
    fun `captures view model draws exporting in the row of its capture`() =
        runTest(dispatcher) {
            val captures = viewModel(listed(job = JobModel.Exporting(first.capture)))

            assertEquals(listOf(RowJob.Exporting, null), captures.loaded().rows.map { it.job })
            assertNull(captures.loaded().jobLine)
        }

    @Test
    fun `captures view model sends prepare share of export when share csv is tapped`() =
        runTest(dispatcher) {
            val counts = TextLine("48,211 sightings", Tone.OK)
            val captures = viewModel(listed(job = JobModel.Exported(first.capture, listOf("/data/captures/a.csv.gz"), counts)))

            captures.shareExport(first.capture, ShareTo.SHARE)

            sent(CapturesIntent.PrepareShare(first.capture, ShareWhat.EXPORT, ShareTo.SHARE))
        }

    @Test
    fun `captures view model sends nothing and shows reason when share csv is locked`() =
        runTest(dispatcher) {
            val unreadable = TextLine("unreadable", Tone.HINT)
            val locked = first.copy(can = allowed(shareExport = unreadable))
            val counts = TextLine("48,211 sightings", Tone.OK)
            val captures = viewModel(listed(listOf(locked, second), JobModel.Exported(locked.capture, emptyList(), counts)))

            captures.shareExport(locked.capture, ShareTo.SAVE)
            advanceUntilIdle()

            assertEquals(unreadable, captures.loaded().rows[0].lock)
            verify(core, never()).send(any())
        }

    @Test
    fun `captures view model shows save result under capture it was asked for`() =
        runTest(dispatcher) {
            whenever { files.save(any()) }.thenReturn(SaveResult.Saved(1))
            val captures = viewModel()

            captures.askShare(second.capture, ShareTo.SAVE)
            captures.share(ShareWhat.EXPORT)
            publish(listed(job = shareReady(9UL, ShareTo.SAVE)))
            publish(listed())

            assertEquals(listOf(null, RowJob.Told(Handed.Saved(1))), captures.loaded().rows.map { it.job })
            assertNull(captures.loaded().jobLine)
        }
}
