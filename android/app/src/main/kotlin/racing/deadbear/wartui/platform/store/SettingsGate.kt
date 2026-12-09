package racing.deadbear.wartui.platform.store

import kotlinx.coroutines.CoroutineDispatcher
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.mapNotNull
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.SettingsException
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption

/** Where the app stands on its settings, which decide whether the app core runs at all. */
sealed interface SettingsGateState {
    /** Not opened yet. */
    data object Opening : SettingsGateState

    /** The settings opened, and the app core runs over them. */
    data class Open(
        val core: AppCore,
    ) : SettingsGateState

    /** The settings could not be opened, so no app core runs. [error] carries its place. */
    data class Refused(
        val error: SettingsException,
    ) : SettingsGateState
}

/**
 * Opening the settings and starting the app core over them: the binding, behind a seam so the
 * gate's rules run in a JVM test. [S] is the binding's `Settings`, which a JVM test cannot
 * construct.
 */
interface Boot<S : Any> {
    /** The settings from their stores. */
    @Throws(SettingsException::class)
    fun settings(): S

    fun core(settings: S): AppCore
}

/**
 * Starts the app core only over settings that open, as the terminal app and the Pager refuse to
 * run on settings they cannot read. Running on defaults would drop the operator's excluded SSIDs
 * and record the networks they excluded.
 *
 * A reset is the operator's way out: it moves [file] aside as `wartui.toml.bad`, where they can
 * still read what they had, clears the stored keys, and opens on defaults.
 *
 * Opening and resetting take turns, each reading the state again once it holds its turn. Each
 * start is a core with a radio of its own, so a reset confirmed twice, or one racing the first
 * open, must start one.
 */
class SettingsGate<S : Any>(
    private val file: File,
    private val secrets: ClearableSecrets,
    private val boot: Boot<S>,
    private val io: CoroutineDispatcher,
) {
    private val mutableState = MutableStateFlow<SettingsGateState>(SettingsGateState.Opening)
    val state: StateFlow<SettingsGateState> = mutableState.asStateFlow()

    /** Held by an open or a reset while it works. */
    private val turn = Mutex()

    /** Open the settings, and start the app core when they open. Does nothing once tried. */
    suspend fun open() =
        turn.withLock {
            if (state.value != SettingsGateState.Opening) return@withLock
            withContext(io) { start() }
        }

    /** Set the refused settings aside and start on defaults. Does nothing unless they were refused. */
    suspend fun reset() =
        turn.withLock {
            if (state.value !is SettingsGateState.Refused) return@withLock
            withContext(io) {
                if (file.exists()) {
                    val aside = File(file.parentFile, "${file.name}.bad")
                    Files.move(file.toPath(), aside.toPath(), StandardCopyOption.REPLACE_EXISTING)
                }
                secrets.clear()
                start()
            }
        }

    /**
     * Sets the state where the core starts, not after the caller resumes: a caller cancelled
     * meanwhile would otherwise drop a running core and leave the settings reading refused.
     */
    private fun start() {
        val settings =
            try {
                boot.settings()
            } catch (e: SettingsException) {
                mutableState.value = SettingsGateState.Refused(e)
                return
            }
        mutableState.value = SettingsGateState.Open(boot.core(settings))
    }

    /** The app core, once the settings have opened. */
    suspend fun opened(): AppCore = state.mapNotNull { (it as? SettingsGateState.Open)?.core }.first()
}
