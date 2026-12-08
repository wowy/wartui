package racing.deadbear.wartui.ui.theme

import androidx.compose.runtime.Immutable
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.sp
import racing.deadbear.wartui.R

/** The one monospace face, and the only place that names its file. */
private val Mono = FontFamily(Font(R.font.departure_mono))

/** Dead Bear Racing's marker, copied in from `assets/DeadBearRacing` at build time. */
private val Marker = FontFamily(Font(R.font.permanent_marker))

/**
 * A short scale, all monospace as a terminal is: [glance] for the counts read at a glance,
 * [title], [body] and [small]. [wordmark] is the marker, and only `Wordmark` sets it.
 */
@Immutable
data class WartuiType(
    val glance: TextStyle,
    val title: TextStyle,
    val body: TextStyle,
    val small: TextStyle,
    val wordmark: TextStyle,
)

internal val Type =
    WartuiType(
        glance = TextStyle(fontFamily = Mono, fontSize = 48.sp, lineHeight = 52.sp),
        title = TextStyle(fontFamily = Mono, fontSize = 20.sp, lineHeight = 26.sp),
        body = TextStyle(fontFamily = Mono, fontSize = 16.sp, lineHeight = 22.sp),
        small = TextStyle(fontFamily = Mono, fontSize = 13.sp, lineHeight = 18.sp),
        wordmark = TextStyle(fontFamily = Marker, fontSize = 36.sp, lineHeight = 44.sp),
    )
