package racing.deadbear.wartui.ui

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone

/**
 * What the territory overlay's controls show beside the switch, on the Settings tab's `map` page
 * and in the Map tab's layers sheet. Every line is the core's, drawn as it reads: the core words
 * the state, the last failure and the data's age.
 *
 * The page shows [lines]; the sheet shows [sheetLines], which leave out a running fetch's line:
 * that is progress, which the page shows beside CANCEL, and the sheet shows only what is in the
 * way.
 */
@Immutable
data class TerritoryLines(
    /** The core's line for what is in the way, then the last failure it told, as given. */
    val lines: List<TextLine>,
    /** [lines] less a running fetch's line, for the layers sheet. */
    val sheetLines: List<TextLine>,
    /** No WDGWars key is set: offer the way to the API keys page. */
    val offersKeys: Boolean,
    /** A fetch runs: offer CANCEL. */
    val offersCancel: Boolean,
    /** How old the stored territories in the map's view are, as the core words it. */
    val age: TextLine?,
    /**
     * The core's line over the map itself: zoomed out past the draw boundary, part of the view
     * with no data, or the view past the cell cap, where the map draws nothing and the operator
     * would otherwise see no reason.
     */
    val mapLine: TextLine? = null,
)

/** The overlay off: nothing beside the switch. */
val NoTerritory = TerritoryLines(lines = emptyList(), sheetLines = emptyList(), offersKeys = false, offersCancel = false, age = null)

/**
 * What [model] shows beside the switch, and over the map. [refused] is the core's line for the
 * view past the cell cap, from the read that refused it: while it stands it is the map's line in
 * every state but `OFF`, over the model's own, since nothing in the view is drawn and zooming in is
 * what helps. A new state in the binding fails to compile here.
 */
fun territoryLines(
    model: TerritoryModel,
    refused: TextLine? = null,
): TerritoryLines {
    val lines = listOfNotNull(model.line, model.told)
    return when (model.state) {
        TerritoryState.OFF -> {
            NoTerritory
        }

        TerritoryState.NEEDS_KEY -> {
            TerritoryLines(lines, sheetLines = lines, offersKeys = true, offersCancel = false, age = model.age, mapLine = refused)
        }

        TerritoryState.FETCHING -> {
            TerritoryLines(
                lines,
                sheetLines = listOfNotNull(model.told),
                offersKeys = false,
                offersCancel = true,
                age = model.age,
                mapLine = refused,
            )
        }

        TerritoryState.READY -> {
            TerritoryLines(lines, sheetLines = lines, offersKeys = false, offersCancel = false, age = model.age, mapLine = refused)
        }

        TerritoryState.ZOOMED_OUT, TerritoryState.PARTLY_MISSING -> {
            TerritoryLines(
                lines,
                sheetLines = lines,
                offersKeys = false,
                offersCancel = false,
                age = model.age,
                mapLine = refused ?: model.line,
            )
        }
    }
}

/**
 * What the `map` page's save for offline shows: the radius choice and REFRESH, or CANCEL while a
 * keep runs, then the core's lines. A keep asks WDGWars only with the overlay on and a key set,
 * so it is offered only then.
 */
@Immutable
data class KeepLines(
    /** The overlay is on and a WDGWars key is set: show the radius choice and its button. */
    val offered: Boolean,
    /** No keep runs: offer REFRESH. */
    val offersRefresh: Boolean,
    /** A keep waits or runs: offer CANCEL. */
    val offersCancel: Boolean,
    /**
     * The running keep's progress, then how the last one ended, then what the phone holds, as the
     * core words them; none while not [offered].
     */
    val lines: List<TextLine>,
)

/** What [model] shows under save for offline. A new state in the binding fails to compile here. */
fun keepLines(model: TerritoryModel): KeepLines {
    val offered =
        when (model.state) {
            TerritoryState.OFF, TerritoryState.NEEDS_KEY -> false
            TerritoryState.FETCHING, TerritoryState.READY, TerritoryState.ZOOMED_OUT, TerritoryState.PARTLY_MISSING -> true
        }
    val running = model.keepProgress
    return KeepLines(
        offered = offered,
        offersRefresh = offered && running == null,
        offersCancel = offered && running != null,
        lines = if (offered) listOfNotNull(running?.let { TextLine(it.line, Tone.HINT) }, model.keepTold, model.stored) else emptyList(),
    )
}
