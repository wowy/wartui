package racing.deadbear.wartui.platform.permissions

import android.content.Context
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update

/**
 * Which permission messages the operator answered NO THANKS, kept on the phone so the answer
 * holds across launches. It is keyed by [AppPermission], so every message that says why before
 * Android's dialog shares it, and Settings' one button shows them all again.
 */
interface SkippedMessages {
    /** The permissions whose message stays down until [showAll]. */
    val skipped: StateFlow<Set<AppPermission>>

    /** NO THANKS on [permission]'s message. */
    fun skip(permission: AppPermission)

    /** Settings' SHOW SKIPPED MESSAGES AGAIN: each message shows at its next action. */
    fun showAll()
}

/**
 * [SkippedMessages] on a small preferences file of its own. The app keeps no backup, so a
 * reinstall forgets what was skipped, as Android forgets what was granted.
 *
 * The file is read once, at construction, and each change is written behind the flow
 * ([android.content.SharedPreferences.Editor.apply]), so a tap never waits on the disk.
 */
class PreferencesSkippedMessages(
    context: Context,
) : SkippedMessages {
    private val preferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    private val held =
        MutableStateFlow(AppPermission.entries.filter { preferences.getBoolean(it.name, false) }.toSet())

    override val skipped: StateFlow<Set<AppPermission>> = held.asStateFlow()

    override fun skip(permission: AppPermission) {
        preferences.edit().putBoolean(permission.name, true).apply()
        held.update { it + permission }
    }

    override fun showAll() {
        preferences.edit().clear().apply()
        held.value = emptySet()
    }

    private companion object {
        const val FILE = "permission-messages-skipped"
    }
}
