package racing.deadbear.wartui.platform.permissions

import android.Manifest
import android.os.Build
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock

/**
 * What the operator grants as "Nearby devices", asked together. The radio stack reads the same
 * two before each request.
 */
internal val BLUETOOTH_PERMISSIONS = listOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)

/**
 * The [PermissionGate]'s rules over a [PermissionPlatform]: which system permissions each
 * [AppPermission] is, and how their answers read as a [Grant].
 *
 * Android does not tell a permission never asked from one refused for good: neither is granted,
 * and neither has a rationale to show. So the gate notes in [asked] each permission it has asked
 * for, once the system has answered: a dialog dismissed without an answer leaves it not asked. It
 * still shows the system's request whenever a permission is not granted, since Android returns at
 * once when it will not show its dialog, so a stale note never stops a real ask.
 *
 * A permission granted in part reads [Grant.Denied]: the operator picked approximate location,
 * and Android still offers precise. Location held approximate reads [Grant.DeniedForGood] once
 * precise was refused for good: the system shows no dialog for it, and only the app's settings
 * grant it. Android tells that apart by precise's rationale alone, since approximate is granted.
 * The state marks that partial grant as [PermissionState.approximate], so the app can ask for
 * precise rather than for location.
 */
class PlatformPermissionGate(
    private val platform: PermissionPlatform,
    private val asked: AskedStore,
) : PermissionGate {
    private val mutableState = MutableStateFlow(read())
    override val state: StateFlow<PermissionState> = mutableState.asStateFlow()

    /** The system shows one request at a time. */
    private val asking = Mutex()

    override suspend fun request(permission: AppPermission): Grant {
        if (grant(permission) == Grant.Granted) {
            refresh()
            return Grant.Granted
        }
        return asking.withLock {
            // Another request may have granted it while this one waited.
            if (grant(permission) != Grant.Granted && platform.request(asks(permission))) {
                asked.markAsked(permission)
            }
            refresh()
            state.value.of(permission)
        }
    }

    override fun refresh() {
        mutableState.value = read()
    }

    private fun read() =
        PermissionState(
            bluetooth = grant(AppPermission.Bluetooth),
            location = grant(AppPermission.Location),
            notifications = grant(AppPermission.Notifications),
            approximate =
                platform.granted(Manifest.permission.ACCESS_COARSE_LOCATION) &&
                    !platform.granted(Manifest.permission.ACCESS_FINE_LOCATION),
        )

    private fun grant(permission: AppPermission): Grant =
        when {
            permission == AppPermission.Notifications && platform.apiLevel < Build.VERSION_CODES.TIRAMISU -> Grant.Granted
            needs(permission).all(platform::granted) -> Grant.Granted
            permission == AppPermission.Location && platform.granted(Manifest.permission.ACCESS_COARSE_LOCATION) -> preciseRefused()
            asks(permission).any(platform::granted) -> Grant.Denied
            asks(permission).any(platform::showsRationale) -> Grant.Denied
            asked.asked(permission) -> Grant.DeniedForGood
            else -> Grant.NotAsked
        }

    /** Location held approximate: whether the system would still offer precise. */
    private fun preciseRefused(): Grant =
        when {
            platform.showsRationale(Manifest.permission.ACCESS_FINE_LOCATION) -> Grant.Denied
            asked.asked(AppPermission.Location) -> Grant.DeniedForGood
            else -> Grant.Denied
        }

    /** The system permissions a request for [permission] shows. */
    private fun asks(permission: AppPermission): List<String> =
        when (permission) {
            AppPermission.Bluetooth -> BLUETOOTH_PERMISSIONS
            AppPermission.Location -> listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION)
            AppPermission.Notifications -> listOf(Manifest.permission.POST_NOTIFICATIONS)
        }

    /**
     * The system permissions that grant [permission]. Location needs the fine one: the operator
     * may pick approximate in the system's dialog, whose fixes are coarser than a capture keeps.
     */
    private fun needs(permission: AppPermission): List<String> =
        when (permission) {
            AppPermission.Bluetooth -> BLUETOOTH_PERMISSIONS
            AppPermission.Location -> listOf(Manifest.permission.ACCESS_FINE_LOCATION)
            AppPermission.Notifications -> listOf(Manifest.permission.POST_NOTIFICATIONS)
        }
}

private fun PermissionState.of(permission: AppPermission): Grant =
    when (permission) {
        AppPermission.Bluetooth -> bluetooth
        AppPermission.Location -> location
        AppPermission.Notifications -> notifications
    }
