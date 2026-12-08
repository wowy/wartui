package racing.deadbear.wartui.ui.theme

import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.LocalTextStyle
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Shapes
import androidx.compose.material3.Typography
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.CompositionLocalProvider
import androidx.compose.runtime.ReadOnlyComposable
import androidx.compose.runtime.staticCompositionLocalOf
import androidx.compose.ui.graphics.RectangleShape
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp

private val LocalColors = staticCompositionLocalOf { WartuiColors.Dark }
private val LocalType = staticCompositionLocalOf { Type }

/** What the kit draws with: its colors, its type, and its boxes' square corners and rules. */
object WartuiTheme {
    val colors: WartuiColors
        @Composable @ReadOnlyComposable
        get() = LocalColors.current

    val type: WartuiType
        @Composable @ReadOnlyComposable
        get() = LocalType.current

    /** Every corner is square, as a terminal's box drawing is. */
    val shape: Shape = RectangleShape

    /** A box's rule, one terminal line thick. */
    val rule: Dp = 1.dp
}

/**
 * The app's one theme: dark, with no light variant and no dynamic color, since the app reads as
 * a terminal wherever it runs. Material's own components, the bottom sheet among them, take the
 * same colors, type and corners.
 */
@Composable
fun WartuiTheme(content: @Composable () -> Unit) {
    val colors = WartuiColors.Dark
    val scheme =
        darkColorScheme(
            primary = colors.text,
            onPrimary = colors.onFill,
            secondary = colors.text,
            onSecondary = colors.onFill,
            background = colors.ground,
            onBackground = colors.text,
            surface = colors.raised,
            onSurface = colors.text,
            surfaceVariant = colors.raised,
            onSurfaceVariant = colors.text,
            surfaceContainerLow = colors.raised,
            outline = colors.dim,
            outlineVariant = colors.dim,
            error = colors.fault,
            onError = colors.onFill,
            scrim = colors.ground.copy(alpha = 0.6f),
        )
    val typography =
        Typography(
            displayLarge = Type.glance,
            titleLarge = Type.title,
            titleMedium = Type.title,
            bodyLarge = Type.body,
            bodyMedium = Type.body,
            bodySmall = Type.small,
            labelLarge = Type.body,
            labelMedium = Type.small,
            labelSmall = Type.small,
        )
    // Material's shapes take corners; these are square, as `WartuiTheme.shape` is.
    val shape = RoundedCornerShape(0.dp)
    val shapes =
        Shapes(
            extraSmall = shape,
            small = shape,
            medium = shape,
            large = shape,
            extraLarge = shape,
        )
    CompositionLocalProvider(LocalColors provides colors, LocalType provides Type) {
        MaterialTheme(colorScheme = scheme, typography = typography, shapes = shapes) {
            CompositionLocalProvider(
                LocalContentColor provides colors.text,
                LocalTextStyle provides Type.body,
                content = content,
            )
        }
    }
}
