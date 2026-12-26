package racing.deadbear.wartui.platform.location

import android.content.Context
import android.content.IntentFilter
import android.location.LocationManager
import kotlinx.coroutines.flow.Flow
import kotlinx.coroutines.flow.distinctUntilChanged
import racing.deadbear.wartui.platform.broadcasts

/** Whether location services are on. With them off, Android gives no scan results over any radio, and no cells. */
internal fun Context.locationServicesOn(): Boolean = getSystemService(LocationManager::class.java)?.isLocationEnabled == true

/** [locationServicesOn] now, and each change of it while collected. */
internal fun Context.locationServices(): Flow<Boolean> =
    broadcasts(IntentFilter(LocationManager.MODE_CHANGED_ACTION), first = ::locationServicesOn) {
        locationServicesOn()
    }.distinctUntilChanged()
