package racing.deadbear.wartui.platform.files

import android.app.Activity
import android.content.ActivityNotFoundException
import android.content.ClipData
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.provider.DocumentsContract
import androidx.activity.ComponentActivity
import androidx.activity.result.ActivityResult
import androidx.activity.result.ActivityResultLauncher
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.FileProvider
import androidx.lifecycle.DefaultLifecycleObserver
import androidx.lifecycle.LifecycleOwner
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.filterNotNull
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.appcore.AppLog
import java.io.File
import java.io.IOException

/**
 * [FileLauncher] on Android: the share sheet over [FileProvider] grants, and the Storage Access
 * Framework's pickers for a save, so the app asks for no storage permission.
 *
 * The activity attaches itself in `onCreate` and detaches in `onDestroy`, as it does to the
 * permission platform. Nothing launches until an attached activity is started: a share the app
 * core readied while the app was in the background opens when the operator comes back, never from
 * the background. A picker's answer waits here, not in the activity, so an activity recreated
 * while the picker is up receives it through its own registration and completes the same wait.
 *
 * A save of one file goes through `ACTION_CREATE_DOCUMENT` built by hand, since the contract's
 * MIME type is fixed when it is registered and the app core gives it at run time. Several files go
 * into a folder the operator picks; Android lets no app pick the storage root or Downloads as one.
 */
class AndroidFileLauncher(
    private val context: Context,
    private val authority: String,
    private val main: CoroutineDispatcher,
    private val io: CoroutineDispatcher,
    private val log: AppLog,
) : FileLauncher {
    /** The attached activity while it is started. */
    private val started = MutableStateFlow<ComponentActivity?>(null)

    /** Read and written on [main] alone, as are [launcher] and [pending]. */
    private var attached: ComponentActivity? = null
    private var launcher: ActivityResultLauncher<Intent>? = null
    private var pending: CompletableDeferred<ActivityResult>? = null
    private val picking = Mutex()

    fun attach(activity: ComponentActivity) {
        attached = activity
        launcher =
            activity.registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
                pending?.complete(result)
            }
        activity.lifecycle.addObserver(
            object : DefaultLifecycleObserver {
                override fun onStart(owner: LifecycleOwner) {
                    started.value = activity
                }

                override fun onStop(owner: LifecycleOwner) {
                    started.compareAndSet(activity, null)
                }

                override fun onDestroy(owner: LifecycleOwner) {
                    owner.lifecycle.removeObserver(this)
                }
            },
        )
    }

    /** Let go of [activity], unless another has attached since. A picker under way still waits. */
    fun detach(activity: ComponentActivity) {
        started.compareAndSet(activity, null)
        if (attached !== activity) return
        attached = null
        launcher = null
    }

    override suspend fun share(files: SharedFiles): Boolean {
        val uris = uris(files.paths)?.takeIf { it.isNotEmpty() } ?: return false
        val send =
            if (uris.size == 1) {
                Intent(Intent.ACTION_SEND).putExtra(Intent.EXTRA_STREAM, uris.first())
            } else {
                Intent(Intent.ACTION_SEND_MULTIPLE).putParcelableArrayListExtra(Intent.EXTRA_STREAM, ArrayList(uris))
            }
        send.setType(files.mime)
        // The grant rides the ClipData too, so it survives the chooser to the app picked.
        send.clipData = clipOf(uris)
        send.addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
        return withContext(main) {
            val activity = started.filterNotNull().first()
            try {
                activity.startActivity(Intent.createChooser(send, null))
                true
            } catch (e: ActivityNotFoundException) {
                log.warn("no app takes a share: ${e.message}")
                false
            }
        }
    }

    override suspend fun save(files: SharedFiles): SaveResult {
        val sources = files.paths.map(::File)
        if (sources.isEmpty()) {
            log.warn("not saved: no files")
            return SaveResult.Failed
        }
        val one = sources.singleOrNull()
        val picker =
            if (one != null) {
                Intent(Intent.ACTION_CREATE_DOCUMENT)
                    .addCategory(Intent.CATEGORY_OPENABLE)
                    .setType(files.mime)
                    .putExtra(Intent.EXTRA_TITLE, one.name)
            } else {
                Intent(Intent.ACTION_OPEN_DOCUMENT_TREE)
            }
        val picked =
            try {
                pick(picker)
            } catch (e: ActivityNotFoundException) {
                log.warn("the phone has no picker for ${picker.action}: ${e.message}")
                return SaveResult.Failed
            }
        val to =
            when (picked) {
                is Pick.Picked -> {
                    picked.uri
                }

                Pick.Canceled -> {
                    return SaveResult.Canceled
                }

                Pick.Unavailable -> {
                    log.warn("not saved: no activity to show the picker")
                    return SaveResult.Failed
                }
            }
        // What a failure discards. The one file's document may be one the operator chose to
        // overwrite, so it joins only once open for writing, when its old content is gone anyway.
        val created = mutableListOf<Uri>()
        return try {
            withContext(io) {
                if (one != null) {
                    copy(one, to) { created += to }
                    SaveResult.Saved(1)
                } else {
                    copyInto(to, sources, files.mime, created)
                }
            }
        } catch (e: CancellationException) {
            withContext(NonCancellable) { discard(created) }
            throw e
        } catch (e: IOException) {
            log.warn("not saved: ${e.message}")
            discard(created)
            SaveResult.Failed
        } catch (e: SecurityException) {
            log.warn("not saved: ${e.message}")
            discard(created)
            SaveResult.Failed
        }
    }

    /** Deletes what a failed save made, so no partial copy is left for a whole one. */
    private suspend fun discard(documents: List<Uri>) =
        withContext(io) {
            documents.forEach { document ->
                try {
                    if (!DocumentsContract.deleteDocument(context.contentResolver, document)) {
                        log.warn("left a partial copy at $document: the provider deleted nothing")
                    }
                } catch (e: IOException) {
                    log.warn("left a partial copy at $document: ${e.message}")
                } catch (e: SecurityException) {
                    log.warn("left a partial copy at $document: ${e.message}")
                } catch (e: UnsupportedOperationException) {
                    log.warn("left a partial copy at $document: ${e.message}")
                }
            }
        }

    /** Each path's `content://` URI, or null for a path the provider does not expose. */
    private suspend fun uris(paths: List<String>): List<Uri>? =
        withContext(io) {
            try {
                // The provider reads each file's canonical path, which touches the disk.
                paths.map { FileProvider.getUriForFile(context, authority, File(it)) }
            } catch (e: IllegalArgumentException) {
                log.warn("not shared: ${e.message}")
                null
            }
        }

    /**
     * The picker's answer to [intent], once an activity is started to show it. [pending] holds one
     * wait, so picks queue on [picking].
     */
    private suspend fun pick(intent: Intent): Pick =
        picking.withLock {
            withContext(main) {
                started.filterNotNull().first()
                // Set with the activity that started, on this thread.
                val launcher = launcher ?: return@withContext Pick.Unavailable
                val answer = CompletableDeferred<ActivityResult>()
                pending = answer
                try {
                    launcher.launch(intent)
                    val result = answer.await()
                    val uri = result.data?.data?.takeIf { result.resultCode == Activity.RESULT_OK }
                    if (uri != null) Pick.Picked(uri) else Pick.Canceled
                } finally {
                    if (pending === answer) pending = null
                }
            }
        }

    /**
     * Writes [file] over [to], calling [opened] once [to] is open and truncated. Several providers
     * keep a longer file's tail under mode `"w"`.
     */
    private fun copy(
        file: File,
        to: Uri,
        opened: () -> Unit = {},
    ) {
        val out = context.contentResolver.openOutputStream(to, "wt") ?: throw IOException("no stream to write ${file.name} to")
        opened()
        out.use { sink -> file.inputStream().use { it.copyTo(sink) } }
    }

    /**
     * Copies [files] into the folder [tree] names, each a new document added to [created].
     *
     * It saves nothing when the folder already holds one of the names: a provider renames a clash
     * per file (`x.db` to `x (1).db`), which would part a database from its WAL.
     */
    private fun copyInto(
        tree: Uri,
        files: List<File>,
        mime: String,
        created: MutableList<Uri>,
    ): SaveResult {
        val folderId = DocumentsContract.getTreeDocumentId(tree)
        val held = names(DocumentsContract.buildChildDocumentsUriUsingTree(tree, folderId))
        val clash = files.firstOrNull { it.name in held }
        if (clash != null) {
            log.warn("not saved: the folder already holds ${clash.name}")
            return SaveResult.Failed
        }
        val folder = DocumentsContract.buildDocumentUriUsingTree(tree, folderId)
        files.forEach { file ->
            // A WAL is SQLite's own file, of no type a folder's app knows.
            val type = if (file.name.endsWith("-wal")) "application/octet-stream" else mime
            val document =
                DocumentsContract.createDocument(context.contentResolver, folder, type, file.name)
                    ?: throw IOException("the folder took no ${file.name}")
            created += document
            copy(file, document)
        }
        return SaveResult.Saved(files.size)
    }

    /** The display names of the documents [children] lists. */
    private fun names(children: Uri): Set<String> {
        val cursor =
            context.contentResolver.query(children, arrayOf(DocumentsContract.Document.COLUMN_DISPLAY_NAME), null, null, null)
                ?: throw IOException("the folder lists nothing")
        return cursor.use { rows ->
            buildSet {
                while (rows.moveToNext()) rows.getString(0)?.let(::add)
            }
        }
    }

    private fun clipOf(uris: List<Uri>): ClipData {
        val clip = ClipData.newRawUri(null, uris.first())
        uris.drop(1).forEach { clip.addItem(ClipData.Item(it)) }
        return clip
    }

    /** What a picker came to. [Unavailable] is no activity to show it, which is a failure, not a cancel. */
    private sealed interface Pick {
        data class Picked(
            val uri: Uri,
        ) : Pick

        data object Canceled : Pick

        data object Unavailable : Pick
    }
}
