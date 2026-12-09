package racing.deadbear.wartui.platform.permissions

/**
 * What [PlatformPermissionGate] reads of the system and asks of it, by the system's permission
 * names. It names no Android type, so the gate's rules run in a JVM test.
 */
interface PermissionPlatform {
    val apiLevel: Int

    fun granted(name: String): Boolean

    /** Whether the system would explain [name] before asking again. False with no activity attached. */
    fun showsRationale(name: String): Boolean

    /**
     * Show the system's request for [names] and wait for the operator's answer. True when the
     * system answered. False when the dialog was dismissed or cancelled, which answers nothing,
     * or when no activity was attached to show it.
     */
    suspend fun request(names: List<String>): Boolean
}

/** Whether the gate has asked for each permission before, which Android does not say. */
interface AskedStore {
    fun asked(permission: AppPermission): Boolean

    fun markAsked(permission: AppPermission)
}
