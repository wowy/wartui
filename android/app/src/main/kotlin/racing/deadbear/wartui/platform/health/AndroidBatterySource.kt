package racing.deadbear.wartui.platform.health

import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.BatteryManager

/**
 * [BatterySource] on `BatteryManager` and the sticky battery-changed broadcast, which carries
 * the voltage and temperature the manager's properties do not. Reading a sticky broadcast
 * registers no receiver.
 */
class AndroidBatterySource(
    private val context: Context,
) : BatterySource {
    private val manager: BatteryManager? = context.getSystemService(BatteryManager::class.java)

    override fun capacity(): Int = manager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CAPACITY) ?: Int.MIN_VALUE

    override fun currentNow(): Int = manager?.getIntProperty(BatteryManager.BATTERY_PROPERTY_CURRENT_NOW) ?: Int.MIN_VALUE

    override fun changed(): BatteryChanged? {
        val intent = context.registerReceiver(null, IntentFilter(Intent.ACTION_BATTERY_CHANGED)) ?: return null
        return BatteryChanged(
            voltageMv = intent.intExtra(BatteryManager.EXTRA_VOLTAGE),
            temperatureTenthsC = intent.intExtra(BatteryManager.EXTRA_TEMPERATURE),
        )
    }
}

private fun Intent.intExtra(name: String): Int? = if (hasExtra(name)) getIntExtra(name, 0) else null
