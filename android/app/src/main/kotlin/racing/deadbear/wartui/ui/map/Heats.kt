package racing.deadbear.wartui.ui.map

import racing.deadbear.wartui.core.Heat as CoreHeat
import racing.deadbear.wartui.ui.kit.Heat as KitHeat

/** The app core's heat as the kit's. A new heat in the binding fails to compile here. */
fun CoreHeat.toKit(): KitHeat =
    when (this) {
        CoreHeat.ZERO -> KitHeat.Zero
        CoreHeat.FEW -> KitHeat.Few
        CoreHeat.SEVERAL -> KitHeat.Several
        CoreHeat.MANY -> KitHeat.Many
        CoreHeat.DENSE -> KitHeat.Dense
    }
