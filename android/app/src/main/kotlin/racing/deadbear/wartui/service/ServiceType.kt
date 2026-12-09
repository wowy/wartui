package racing.deadbear.wartui.service

import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

/** The foreground service's types, as the app decides them. `ServiceTypeMask.kt` gives Android's. */
enum class ServiceType { Location, ConnectedDevice }

/**
 * The types the service may run as under [permissions]. Android 14 and later throw for a type
 * whose runtime permission is not held, so each type follows its own grant.
 *
 * Location counts only when precise: an approximate-only grant reads as refused, and the feed
 * refuses its fixes anyway. Empty means the service is not started, and the scan runs only while
 * the app is in the foreground.
 */
fun serviceTypes(permissions: PermissionState): Set<ServiceType> =
    buildSet {
        if (permissions.location == Grant.Granted) add(ServiceType.Location)
        if (permissions.bluetooth == Grant.Granted) add(ServiceType.ConnectedDevice)
    }
