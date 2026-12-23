package racing.deadbear.wartui.source

/** What stands between a pump and its scan. */
internal enum class Gate { Refused, RadioOff, Open }

/** Refused comes first: with the grant missing, what else is off is not the operator's next step. */
internal fun gateOf(
    granted: Boolean,
    locationOn: Boolean,
    radioOn: Boolean,
): Gate =
    when {
        !granted -> Gate.Refused
        !locationOn || !radioOn -> Gate.RadioOff
        else -> Gate.Open
    }

internal const val MICROS_PER_MS = 1_000L
