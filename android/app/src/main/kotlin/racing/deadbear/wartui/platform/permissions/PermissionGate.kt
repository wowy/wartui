package racing.deadbear.wartui.platform.permissions

import kotlinx.coroutines.flow.StateFlow

/** What the app asks the operator to grant, each as the system's screens name it. */
enum class AppPermission { Bluetooth, Location, Notifications }

/**
 * Where a permission stands. [NotAsked] and [DeniedForGood] look the same to Android, so the
 * gate tells them apart by whether it has asked before.
 */
enum class Grant { Granted, NotAsked, Denied, DeniedForGood }

data class PermissionState(
    val bluetooth: Grant,
    val location: Grant,
    val notifications: Grant,
    /**
     * Location held approximate: coarse granted without fine. [location] still reads
     * [Grant.Denied] or [Grant.DeniedForGood], and this tells that refusal from one of location
     * itself, since the remedy differs: the operator granted location, only not precise.
     */
    val approximate: Boolean = false,
)

/** Where [permission] stands. */
internal fun PermissionState.of(permission: AppPermission): Grant =
    when (permission) {
        AppPermission.Bluetooth -> bluetooth
        AppPermission.Location -> location
        AppPermission.Notifications -> notifications
    }

/**
 * The app's runtime permissions, for a ViewModel, which holds no Context. It asks; whether
 * Bluetooth can be used when a request arrives stays the radio stack's own check.
 */
interface PermissionGate {
    val state: StateFlow<PermissionState>

    /** Ask, and return what the operator answered. Returns at once when already granted. */
    suspend fun request(permission: AppPermission): Grant

    /** Read the grants again: the operator may have changed them in system settings. */
    fun refresh()
}

/** The system's own screens. Phases 17, 19 and 21 call these from ViewModels, which hold no Context. */
interface SystemScreens {
    fun appSettings()

    fun bluetoothSettings()

    fun locationSettings()

    /** Developer options, where Android's Wi-Fi scan throttling is switched. */
    fun developerOptions()

    /** About phone, where tapping Build number shows Developer options. */
    fun aboutPhone()

    /** The system's enable-Bluetooth prompt; whether the operator allowed Bluetooth on. */
    suspend fun enableBluetooth(): Boolean
}
