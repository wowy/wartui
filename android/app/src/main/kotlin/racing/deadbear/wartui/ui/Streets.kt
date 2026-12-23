package racing.deadbear.wartui.ui

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone

/**
 * What the `map` page's save for offline for the streets shows: the radius choice, what a keep
 * here does, and REFRESH, or CANCEL while a keep waits or runs, then the core's lines, the areas'
 * total and a row for each area. A keep fetches from OpenFreeMap, so it is offered only while the
 * streets are on the map.
 *
 * A row's REMOVE is offered only while no keep waits or runs: the core places a keep against the
 * areas as it starts, and its order may name the one a removal would take.
 */
@Immutable
data class StreetsKeepLines(
    /** The streets are on the map: show the radius choice and its button. */
    val offered: Boolean,
    /** No keep waits or runs: offer REFRESH. */
    val offersRefresh: Boolean,
    /** A keep waits or runs: offer CANCEL. */
    val offersCancel: Boolean,
    /** What a keep around the phone does to the areas, as the core words it; none without a position. */
    val next: TextLine? = null,
    /**
     * The running keep's progress, then how the last one ended, as the core words them; none while
     * not [offered].
     */
    val lines: List<TextLine>,
    /** The areas held, together, as the core words it; none for none. */
    val total: TextLine? = null,
    /** Each area held, newest first, as the core words it. */
    val areas: List<StreetsArea> = emptyList(),
    /** No keep waits or runs: a row's REMOVE takes a tap. */
    val offersRemove: Boolean = false,
)

/** The streets off: nothing. */
val NoStreetsKeep = StreetsKeepLines(offered = false, offersRefresh = false, offersCancel = false, lines = emptyList())

/** What [model] shows under the streets' save for offline, with the streets on the map while [streetsOn]. */
fun streetsKeepLines(
    model: StreetsKeepModel,
    streetsOn: Boolean,
): StreetsKeepLines {
    if (!streetsOn) return NoStreetsKeep
    val running = model.progress
    return StreetsKeepLines(
        offered = true,
        offersRefresh = running == null,
        offersCancel = running != null,
        next = model.next,
        lines = listOfNotNull(running?.let { TextLine(it.line, Tone.HINT) }, model.told),
        total = model.total,
        areas = model.areas,
        offersRemove = running == null,
    )
}

/** What a keep at [radius] takes around the phone now, as the core words it: null for a radius it does not offer. */
fun streetsEstimate(
    model: StreetsKeepModel,
    radius: KeepRadius,
): String? = model.radii.firstOrNull { it.radius == radius }?.estimate
