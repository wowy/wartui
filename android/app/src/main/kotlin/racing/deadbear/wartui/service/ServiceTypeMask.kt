package racing.deadbear.wartui.service

import android.content.pm.ServiceInfo

/** [types] as the mask `startForeground` takes. */
internal fun serviceTypeMask(types: Set<ServiceType>): Int = types.fold(0) { mask, type -> mask or type.mask() }

/** The types [mask] names, for the service's log line. */
internal fun serviceTypesOf(mask: Int): Set<ServiceType> = ServiceType.entries.filter { mask and it.mask() != 0 }.toSet()

private fun ServiceType.mask(): Int =
    when (this) {
        ServiceType.Location -> ServiceInfo.FOREGROUND_SERVICE_TYPE_LOCATION
        ServiceType.ConnectedDevice -> ServiceInfo.FOREGROUND_SERVICE_TYPE_CONNECTED_DEVICE
    }
