package racing.deadbear.wartui.ui

import androidx.compose.runtime.Immutable
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine

/**
 * What the territory overlay's controls show beside the switch, on the Settings tab's `map` page
 * and in the Map tab's layers sheet. Every line is the core's, drawn as it reads: the core words
 * the state, the last failure and the data's age.
 */
@Immutable
data class TerritoryLines(
    /** The core's line for what is in the way, then the last failure it told, as given. */
    val lines: List<TextLine>,
    /** No WDGWars key is set: offer the way to the API keys page. */
    val offersKeys: Boolean,
    /** A fetch runs: offer CANCEL. */
    val offersCancel: Boolean,
    /** How old the stored territories in the map's view are, as the core words it. */
    val age: TextLine?,
)

/** The overlay off: nothing beside the switch. */
val NoTerritory = TerritoryLines(lines = emptyList(), offersKeys = false, offersCancel = false, age = null)

/** What [model] shows beside the switch. A new state in the binding fails to compile here. */
fun territoryLines(model: TerritoryModel): TerritoryLines {
    val lines = listOfNotNull(model.line, model.told)
    return when (model.state) {
        TerritoryState.OFF -> {
            NoTerritory
        }

        TerritoryState.NEEDS_KEY -> {
            TerritoryLines(lines, offersKeys = true, offersCancel = false, age = model.age)
        }

        TerritoryState.FETCHING -> {
            TerritoryLines(lines, offersKeys = false, offersCancel = true, age = model.age)
        }

        TerritoryState.ZOOMED_OUT, TerritoryState.READY, TerritoryState.PARTLY_MISSING -> {
            TerritoryLines(lines, offersKeys = false, offersCancel = false, age = model.age)
        }
    }
}
