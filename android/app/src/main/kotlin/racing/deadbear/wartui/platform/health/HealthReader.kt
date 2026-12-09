package racing.deadbear.wartui.platform.health

import racing.deadbear.wartui.core.Health

/**
 * The phone's battery, as the platform reports it, before any conversion. It names no Android
 * type, so the reader's rules run in a JVM test.
 */
interface BatterySource {
    /** `BatteryManager`'s capacity property, in percent; `Int.MIN_VALUE` where the phone cannot read it. */
    fun capacity(): Int

    /** `BatteryManager`'s current-now property, in microamps; `Int.MIN_VALUE` where the phone cannot read it. */
    fun currentNow(): Int

    /** The last battery-changed broadcast, or null when the system holds none. */
    fun changed(): BatteryChanged?
}

/** What the battery-changed broadcast carries, each null where it carries no such extra. */
data class BatteryChanged(
    val voltageMv: Int?,
    val temperatureTenthsC: Int?,
)

/**
 * The binding's [Health] from the phone's battery. A field the phone cannot read stays absent
 * rather than reading as zero, which a capture row would record as a real value. The record's
 * `throttled` is a Raspberry Pi's word, so a phone leaves it absent.
 */
class HealthReader(
    private val battery: BatterySource,
) {
    fun read(): Health {
        val changed = battery.changed()
        return Health(
            throttled = null,
            socTempMc = changed?.temperatureTenthsC?.let { it * MILLI_PER_TENTH },
            batteryMv = changed?.voltageMv,
            batteryMa = battery.currentNow().readable()?.let { it / MICRO_PER_MILLI },
            batteryPct =
                battery
                    .capacity()
                    .readable()
                    ?.takeIf { it in 0..100 }
                    ?.toUByte(),
        )
    }
}

/** Null for the platform's mark of a property it cannot read. */
private fun Int.readable(): Int? = takeIf { it != Int.MIN_VALUE }

private const val MILLI_PER_TENTH = 100
private const val MICRO_PER_MILLI = 1000
