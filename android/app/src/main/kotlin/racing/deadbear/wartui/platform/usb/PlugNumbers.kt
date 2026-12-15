package racing.deadbear.wartui.platform.usb

/**
 * A number for each plug: one device, from when a reading lists it until it is unplugged. A number
 * is never used twice, so whatever is noted of a plug lapses with it.
 *
 * Android's device id cannot be that number. It comes from the device's path on the bus, and the
 * phone may give a replugged device the path it had.
 */
class PlugNumbers {
    private var last = 0

    /** Each listed device's plug, by Android's device id. Replaced whole, so [deviceId] reads it from any thread. */
    @Volatile
    private var plugs: Map<Int, Int> = emptyMap()

    /**
     * The plug of each device in [listed], by its device id. A device keeps its plug while every
     * reading lists it. On the thread [unplugged] is called on, alone.
     */
    fun read(listed: List<Int>): Map<Int, Int> {
        plugs = listed.associateWith { plugs[it] ?: ++last }
        return plugs
    }

    /**
     * Device [deviceId] was unplugged. Its plug ends even when the next reading lists the device:
     * a quick replug can be over before any reading misses it.
     */
    fun unplugged(deviceId: Int) {
        plugs = plugs - deviceId
    }

    /** Android's id for the device of [plug], or null once the plug has ended. */
    fun deviceId(plug: Int): Int? = plugs.entries.firstOrNull { it.value == plug }?.key
}
