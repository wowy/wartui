package racing.deadbear.wartui.ui

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone

/**
 * What the `map` page's keep for offline for the streets shows: the radius choice and REFRESH, or
 * CANCEL while a keep waits or runs, then the core's lines. A keep fetches from OpenFreeMap, so it
 * is offered only while the streets are on the map.
 */
@Immutable
data class StreetsKeepLines(
    /** The streets are on the map: show the radius choice and its button. */
    val offered: Boolean,
    /** No keep waits or runs: offer REFRESH. */
    val offersRefresh: Boolean,
    /** A keep waits or runs: offer CANCEL. */
    val offersCancel: Boolean,
    /**
     * The running keep's progress, then how the last one ended, then what the phone holds, as the
     * core words them; none while not [offered].
     */
    val lines: List<TextLine>,
)

/** The streets off: nothing. */
val NoStreetsKeep = StreetsKeepLines(offered = false, offersRefresh = false, offersCancel = false, lines = emptyList())

/** What [model] shows under the streets' keep for offline, with the streets on the map while [streetsOn]. */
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
        lines = listOfNotNull(running?.let { TextLine(it.line, Tone.HINT) }, model.told, model.held),
    )
}

/** What a keep at [radius] takes around the phone now, as the core words it: null for a radius it does not offer. */
fun streetsEstimate(
    model: StreetsKeepModel,
    radius: KeepRadius,
): String? = model.radii.firstOrNull { it.radius == radius }?.estimate
