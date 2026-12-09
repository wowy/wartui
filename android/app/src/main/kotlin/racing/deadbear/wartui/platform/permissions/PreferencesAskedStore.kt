package racing.deadbear.wartui.platform.permissions

import android.content.Context

/**
 * [AskedStore] on a small preferences file of its own. The app keeps no backup, so a reinstall
 * forgets what was asked, as Android forgets what was granted.
 */
class PreferencesAskedStore(
    context: Context,
) : AskedStore {
    private val preferences = context.getSharedPreferences(FILE, Context.MODE_PRIVATE)

    override fun asked(permission: AppPermission): Boolean = preferences.getBoolean(permission.name, false)

    override fun markAsked(permission: AppPermission) {
        preferences.edit().putBoolean(permission.name, true).apply()
    }

    private companion object {
        const val FILE = "permissions-asked"
    }
}
