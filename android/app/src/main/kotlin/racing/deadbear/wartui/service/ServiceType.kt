package racing.deadbear.wartui.service

import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

/** The foreground service's types, as the app decides them. `ServiceTypeMask.kt` gives Android's. */
enum class ServiceType { Location, ConnectedDevice }

/**
 * The types the service may run as under [permissions], in [stage], with the device over [link],
 * which is null in a capture from the phone's own radios.
 * Android 14 and later throw for a type whose requirement is not met, so each type follows its own.
 *
 * Connected device needs the Bluetooth grant or the operator's grant of an attached USB device.
 * [link] stands for the second, since it reads USB only once that grant opened the link. It stays
 * USB through a pulled cable, so the type and the service outlast one with the screen off, when
 * Android refuses a new start.
 *
 * Location counts only when precise: an approximate-only grant reads as refused, and the feed
 * refuses its fixes anyway. It is enough by itself: a capture with no device runs as location alone
 * where Bluetooth is not granted. An update places nothing, so in [Stage.UPDATING] the service runs as
 * connected device alone, whatever the location grant. Empty means the service is not started,
 * and the scan or the update runs only while the app is in the foreground.
 */
fun serviceTypes(
    permissions: PermissionState,
    link: LinkOver?,
    stage: Stage,
): Set<ServiceType> {
    val placed =
        when (stage) {
            Stage.UPDATING -> {
                false
            }

            Stage.NO_BRIDGE,
            Stage.CONNECTING,
            Stage.IDLE,
            Stage.WAITING_FOR_FIX,
            Stage.SCANNING,
            Stage.STOPPING,
            Stage.SUMMARY,
            -> {
                true
            }
        }
    return buildSet {
        if (placed && permissions.location == Grant.Granted) add(ServiceType.Location)
        if (permissions.bluetooth == Grant.Granted || link == LinkOver.USB) add(ServiceType.ConnectedDevice)
    }
}
