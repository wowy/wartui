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

/** Whether the app core runs yet. */
sealed interface SettingsGateState {
    /** The settings are being read. */
    data object Opening : SettingsGateState

    /** The settings are open, and the app core runs over them. */
    data class Open(
        val core: AppCore,
    ) : SettingsGateState
}

/**
 * Opens the settings and starts the app core over them, off the main thread: [start] does both, and
 * reads the settings file and decrypts the keys as it does.
 *
 * Opening cannot fail. A setting that cannot be read costs that setting alone, and the app core
 * names it.
 *
 * Each start is a core with a radio of its own, so opens take turns and only the first starts one.
 */
class SettingsGate(
    private val io: CoroutineDispatcher,
    private val start: () -> AppCore,
) {
    private val mutableState = MutableStateFlow<SettingsGateState>(SettingsGateState.Opening)
    val state: StateFlow<SettingsGateState> = mutableState.asStateFlow()

    private val turn = Mutex()

    /** Open the settings and start the app core. Does nothing once open. */
    suspend fun open() =
        turn.withLock {
            if (state.value != SettingsGateState.Opening) return@withLock
            // The state is set where the core starts, not after the caller resumes: a caller
            // cancelled meanwhile would otherwise drop a running core.
            withContext(io) { mutableState.value = SettingsGateState.Open(start()) }
        }

    /** The app core, once the settings have opened. */
    suspend fun opened(): AppCore = state.mapNotNull { (it as? SettingsGateState.Open)?.core }.first()
}
