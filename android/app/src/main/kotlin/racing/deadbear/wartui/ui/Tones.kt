package racing.deadbear.wartui.ui

import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** The app core's tone as the kit's. A new tone in the binding fails to compile here. */
fun CoreTone.toKit(): KitTone =
    when (this) {
        CoreTone.TEXT -> KitTone.Text
        CoreTone.HINT -> KitTone.Hint
        CoreTone.OK -> KitTone.Ok
        CoreTone.WARNING -> KitTone.Warning
        CoreTone.FAULT -> KitTone.Fault
    }

/** A [TextLine] the app core worded, drawn as it reads. */
@Composable
fun StatusLine(
    line: TextLine,
    modifier: Modifier = Modifier,
    maxLines: Int = 1,
) {
    StatusLine(text = line.text, tone = line.tone.toKit(), modifier = modifier, maxLines = maxLines)
}
