package racing.deadbear.wartui.ui.theme

import androidx.compose.runtime.Immutable
import androidx.compose.ui.graphics.Color
import racing.deadbear.wartui.ui.kit.Heat
import racing.deadbear.wartui.ui.kit.Tone

/**
 * Every color the app draws with. There is one set, dark, since the app reads as a terminal.
 *
 * [tone] and [heat] are the only places a kit value becomes a color, so a new [Tone] or [Heat]
 * fails to compile until it has one.
 */
@Immutable
data class WartuiColors(
    /** The screen: near-black, cast toward the icon's green. */
    val ground: Color,
    /** A sheet or a tab bar, a step above the ground. */
    val raised: Color,
    /** Ordinary text, a phosphor's light. */
    val text: Color,
    /** Text set on a filled tile or a selected tab. */
    val onFill: Color,
    /** Rules, and rows that are locked. */
    val dim: Color,
    /** Secondary detail: a gray, apart from the phosphor's green. */
    val hint: Color,
    val ok: Color,
    val notice: Color,
    val warning: Color,
    val fault: Color,
    val heatZero: Color,
    val heatFew: Color,
    val heatSeveral: Color,
    val heatMany: Color,
    val heatDense: Color,
) {
    fun tone(tone: Tone): Color =
        when (tone) {
            Tone.Text -> text
            Tone.Hint -> hint
            Tone.Ok -> ok
            Tone.Notice -> notice
            Tone.Warning -> warning
            Tone.Fault -> fault
        }

    fun heat(heat: Heat): Color =
        when (heat) {
            Heat.Zero -> heatZero
            Heat.Few -> heatFew
            Heat.Several -> heatSeveral
            Heat.Many -> heatMany
            Heat.Dense -> heatDense
        }

    companion object {
        /**
         * The hint's gray and the notice, warning and fault colors, a teal, yellow and red, are at
         * the values the Pager draws them with (`crates/wartui-pager/src/screen.rs`), so one state
         * reads alike on every front end. Ordinary text is the terminal's green, and ok a lighter
         * phosphor green that stands apart from it; the Pager draws its text white.
         *
         * Heat follows inferno's upper range: its lightness rises step by step, so the order
         * reads without hue, to a color-blind eye too, and its dimmest step still shows over a
         * dark map.
         *
         * `ground` is also the window's background (`res/values/colors.xml`), so nothing flashes
         * before Compose draws.
         */
        val Dark =
            WartuiColors(
                ground = Color(0xFF060C06),
                raised = Color(0xFF0D1A0C),
                text = Color(0xFF2ECC40),
                onFill = Color(0xFF060C06),
                dim = Color(0xFF4A6B46),
                hint = Color(0xFF9A9A9A),
                ok = Color(0xFFA4F09C),
                notice = Color(0xFF229E9E),
                warning = Color(0xFFFFDC00),
                fault = Color(0xFFFF4136),
                heatZero = Color(0xFF6A176E),
                heatFew = Color(0xFFB1325A),
                heatSeveral = Color(0xFFE8642A),
                heatMany = Color(0xFFFBB32F),
                heatDense = Color(0xFFFCFFA4),
            )
    }
}
