package racing.deadbear.wartui.ui.map

/** MapLibre's own idea of whether the phone is online, and the phone's network under it. */
internal interface MapConnection {
    /**
     * Tells MapLibre the phone is [online] or not, whatever Android says; null leaves it to Android.
     * Online after not, it sends each request it holds that failed for want of a network. A tile's
     * is not among them: MapLibre drops it with its first answer.
     */
    fun tell(online: Boolean?)

    /** The phone's network now, by a number each network has alone; null with none. */
    fun network(): Long?

    /**
     * Calls [changed] on the main thread with the phone's network as it changes, null once there is
     * none, until the answer is closed. Android reports the network there at the start too.
     */
    fun watch(changed: (Long?) -> Unit): AutoCloseable
}

/**
 * Keeps MapLibre asking for tiles with no network, while anything holds it online.
 *
 * While Android reports no network, MapLibre parks every HTTP request until it returns. The
 * territories' tiles are HTTP requests to it, though the app answers them, so a drive with no signal
 * would draw none of the territories the phone holds. Told it is online, MapLibre asks.
 *
 * MapLibre then hears nothing of the network's return, so the hold watches the network itself. When
 * a new one comes it does two things. It tells MapLibre it went offline and came back, which sends
 * again at once the requests MapLibre holds on to after a failure: a style's, its glyphs' and
 * sprites', and a streets keep's. Then it tells each holder, for the street tiles in view: MapLibre
 * holds no request for a tile that failed, so each map has to make it ask ([FailedStreets]). The
 * network that was there as the hold began is no return, though Android reports it.
 *
 * MapLibre's state is the process's, so this is too, and it counts its holders: a map view made as
 * the tab returns may overlap the one on its way out. Main thread only.
 */
internal class OnlineHold(
    private val connection: MapConnection,
) {
    /** Each holder, with what it does as a network returns. */
    private val holders = mutableMapOf<Any, () -> Unit>()
    private var network: Long? = null
    private var watch: AutoCloseable? = null

    /**
     * Holds MapLibre online until [holder] is dropped, and calls [returned] at each network that
     * comes meanwhile. A second hold by it does nothing.
     */
    fun hold(
        holder: Any,
        returned: () -> Unit,
    ) {
        if (holder in holders) return
        holders[holder] = returned
        if (holders.size > 1) return
        connection.tell(true)
        network = connection.network()
        watch = connection.watch(::changed)
    }

    /** Ends [holder]'s hold. With the last one gone MapLibre goes by Android again. */
    fun drop(holder: Any) {
        if (holders.remove(holder) == null || holders.isNotEmpty()) return
        watch?.close()
        watch = null
        connection.tell(null)
    }

    private fun changed(to: Long?) {
        // One already on its way as the last hold ended.
        if (holders.isEmpty()) return
        if (to == network) return
        network = to
        if (to == null) return
        connection.tell(false)
        connection.tell(true)
        holders.values.toList().forEach { it() }
    }
}
