package racing.deadbear.wartui.ui.map

/**
 * The bench build's camera extras from `adb shell am start`, as the activity reads them: each is
 * null when absent. `lat`, `lon` and `zoom` place the camera; `to_zoom` and `ms` sweep the zoom;
 * `overlay` sets the WDGWars territories switch.
 */
data class BenchExtras(
    val lat: Float? = null,
    val lon: Float? = null,
    val zoom: Float? = null,
    val toZoom: Float? = null,
    val ms: Long? = null,
    val overlay: Boolean? = null,
)

/** What a bench's extras ask of the Map tab: a camera [move], the territories switch, or both. */
data class BenchCamera(
    val move: CameraTarget?,
    val overlay: Boolean?,
)

/**
 * What [extras] ask, null when [enabled] is off or they ask nothing. A part is taken only whole
 * and in range: a place needs `lat`, `lon` and `zoom`, and a sweep `to_zoom` and `ms`. A part
 * missing a value is dropped, and the others stand. A place is a [CameraTarget.Jump], set at once,
 * so the only rest it brings is at the place asked for.
 */
fun benchCamera(
    enabled: Boolean,
    extras: BenchExtras,
): BenchCamera? {
    if (!enabled) return null
    val place = place(extras)
    val sweep = sweep(extras)
    val move =
        when {
            sweep != null -> CameraTarget.Sweep(from = place, toZoom = sweep.first, durationMs = sweep.second)
            place != null -> place
            else -> null
        }
    if (move == null && extras.overlay == null) return null
    return BenchCamera(move, extras.overlay)
}

private fun place(extras: BenchExtras): CameraTarget.Jump? {
    val lat = extras.lat?.toDouble()?.takeIf { it.isFinite() && it in -MAX_LAT..MAX_LAT } ?: return null
    val lon = extras.lon?.toDouble()?.takeIf { it.isFinite() && it in -MAX_LON..MAX_LON } ?: return null
    val zoom = extras.zoom?.let(::zoomOf) ?: return null
    return CameraTarget.Jump(LatLon(lat, lon), zoom)
}

private fun sweep(extras: BenchExtras): Pair<Double, Int>? {
    val to = extras.toZoom?.let(::zoomOf) ?: return null
    val ms = extras.ms?.takeIf { it in 1..MAX_SWEEP_MS } ?: return null
    return to to ms.toInt()
}

private fun zoomOf(zoom: Float): Double? = zoom.toDouble().takeIf { it.isFinite() && it in 0.0..MAX_ZOOM }

private const val MAX_LAT = 90.0
private const val MAX_LON = 180.0

/** The deepest zoom MapLibre's camera reaches. */
private const val MAX_ZOOM = 25.5

/** A minute: a longer sweep is a typo. */
private const val MAX_SWEEP_MS = 60_000L
