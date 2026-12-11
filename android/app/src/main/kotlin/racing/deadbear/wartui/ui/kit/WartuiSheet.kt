package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.ModalBottomSheet
import androidx.compose.material3.ModalBottomSheetProperties
import androidx.compose.material3.SheetValue
import androidx.compose.material3.rememberBottomSheetState
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

// The sheet opens whole and leaves whole, with no half-open stop.
@OptIn(ExperimentalMaterial3Api::class)
private val OpenOrHidden = setOf(SheetValue.Hidden, SheetValue.Expanded)

/**
 * The kit's one bottom sheet: the raised container under a top rule, with no drag handle. Every
 * sheet the app shows is built on it, so they all look and leave alike.
 *
 * A [dismissable] sheet leaves on a swipe, a tap outside it or back, each of which calls
 * [onDismiss]. One that is not refuses all three, for a sheet whose work must be stopped by its
 * own button: an upload being sent.
 *
 * The caller shows it by composing it and hides it by not, so whether it is up is the caller's
 * state.
 *
 * @param modifier applies to the sheet's surface inside its own window, so a parent's alignment
 *   does not belong there.
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun WartuiSheet(
    onDismiss: () -> Unit,
    modifier: Modifier = Modifier,
    dismissable: Boolean = true,
    content: @Composable ColumnScope.() -> Unit,
) {
    // The check reads the latest answer through one lambda: an upload's sheet turns undismissable
    // while it sends and dismissable again once it ends. The state is keyed on the lambda, so one
    // that captured `dismissable` itself would rebuild the state, and replay its opening, each time.
    val allowed by rememberUpdatedState(dismissable)
    val state =
        rememberBottomSheetState(
            initialValue = SheetValue.Hidden,
            enabledValues = OpenOrHidden,
            confirmValueChange = { value -> allowed || value != SheetValue.Hidden },
        )
    ModalBottomSheet(
        onDismissRequest = { if (allowed) onDismiss() },
        modifier = modifier,
        sheetState = state,
        sheetGesturesEnabled = dismissable,
        shape = WartuiTheme.shape,
        containerColor = WartuiTheme.colors.raised,
        contentColor = WartuiTheme.colors.text,
        dragHandle = null,
        properties =
            ModalBottomSheetProperties(
                shouldDismissOnBackPress = dismissable,
                shouldDismissOnClickOutside = dismissable,
            ),
    ) {
        // A body taller than the screen scrolls. Only here: a preview draws the body inside a
        // screen that scrolls already.
        WartuiSheetContent(
            modifier = Modifier.navigationBarsPadding().verticalScroll(rememberScrollState()),
            content = content,
        )
    }
}

/** The sheet's body, apart from the sheet, which a preview cannot draw outside a window. */
@Composable
internal fun WartuiSheetContent(
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    val colors = WartuiTheme.colors
    Column(modifier = modifier.fillMaxWidth().background(colors.raised)) {
        Box(modifier = Modifier.fillMaxWidth().height(WartuiTheme.rule).background(colors.dim))
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
    }
}
