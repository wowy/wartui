package racing.deadbear.wartui.ui.settings

import android.view.View
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.clearText
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.retain.retain
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalFocusManager
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.Tone
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** What the API keys page's taps call, each the ViewModel's action. */
data class KeysActions(
    val onSet: (KeyName, String) -> Unit,
    val onAskClear: (KeyName) -> Unit,
    val onConfirmClear: () -> Unit,
    val onCancelClear: () -> Unit,
)

/**
 * The API keys page: each key, masked, a field to type a new one, SET and CLEAR. SET saves at
 * once. It also puts the keyboard away, so the other fields show. CLEAR asks first, while
 * [clearConfirm] names the key: a cleared key is gone from the phone and has to be typed again.
 *
 * A key's text lives only in its field, and leaves it for the app core on SET. The field keeps
 * its text after SET until the key's mask changes, so a key that failed to save is still there to
 * set again. It clears then only if it still holds the text sent, so what was typed after SET
 * stays, and forgets its undo history, so undo cannot bring the key back. The draft key and its
 * SET are held with `retain`, in memory only. They survive the phone turning, and are forgotten
 * when the page closes or the process dies. They are never `rememberSaveable` or
 * `rememberTextFieldState`, which saves too, so no key reaches the saved-state Bundle that Android
 * writes when it stops the app. The fields are password fields with no suggestions, and while the
 * page shows, the window takes no screenshot and no recents thumbnail and offers nothing to
 * autofill: the masked keys are on screen.
 */
@Composable
fun ApiKeysPage(
    keys: KeysShown,
    clearConfirm: KeyName?,
    actions: KeysActions,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    SecureWindow()
    Box(modifier = modifier.fillMaxSize()) {
        SettingsPage(title = stringResource(R.string.settings_api_keys), onBack = onBack) {
            KeyName.entries.forEach { name ->
                key(name) { KeyBox(name, keys.masked(name), actions) }
            }
            Text(text = stringResource(R.string.keys_line), color = WartuiTheme.colors.hint, style = WartuiTheme.type.small)
        }
        clearConfirm?.let { name ->
            DestructiveConfirm(
                line = stringResource(R.string.keys_clear_confirm, stringResource(name.label())),
                onYes = actions.onConfirmClear,
                onNo = actions.onCancelClear,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
    }
}

@Composable
private fun KeyBox(
    name: KeyName,
    masked: String?,
    actions: KeysActions,
) {
    val field = retain { TextFieldState() }
    var sent by retain { mutableStateOf<SetSent?>(null) }
    val focus = LocalFocusManager.current
    LaunchedEffect(masked, sent) {
        val set = sent ?: return@LaunchedEffect
        if (keyLanded(set.before, masked)) {
            if (field.text.contentEquals(set.text)) {
                field.clearText()
                // Undo would bring the saved key back into the field.
                field.undoState.clearHistory()
            }
            sent = null
        }
    }
    Column(modifier = Modifier.padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = stringResource(name.label()),
                modifier = Modifier.weight(1f),
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
            )
            if (masked != null) {
                StatusLine(masked, Tone.Ok)
            } else {
                StatusLine(stringResource(R.string.key_not_set), Tone.Hint)
            }
        }
        SecureEntryField(
            state = field,
            keyboardOptions =
                KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Password,
                    imeAction = ImeAction.Done,
                ),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BlockButton(
                text = stringResource(R.string.keys_set),
                onClick = {
                    val text = field.text.toString()
                    sent = SetSent(before = masked, text = text)
                    actions.onSet(name, text)
                    focus.clearFocus()
                },
                modifier = Modifier.weight(1f),
                enabled = field.text.isNotBlank(),
            )
            BlockButton(
                text = stringResource(R.string.keys_clear),
                onClick = { actions.onAskClear(name) },
                modifier = Modifier.weight(1f),
                enabled = masked != null,
            )
        }
    }
}

/** A SET the page sent: [text], against the key's mask as it stood then. */
private data class SetSent(
    val before: String?,
    val text: String,
)

/**
 * Whether a SET landed: the key's mask moved from [before] to [after]. A failed save leaves the
 * mask as it was. So does a save of the text already saved, which changes nothing to see.
 */
internal fun keyLanded(
    before: String?,
    after: String?,
): Boolean = after != before

/**
 * Keeps the window out of screenshots, screen recordings and the recents thumbnail, and out of
 * autofill, while the page is composed, and gives both back when it leaves.
 */
@Composable
private fun SecureWindow() {
    if (LocalInspectionMode.current) return
    val window = LocalActivity.current?.window
    val view = LocalView.current
    DisposableEffect(window, view) {
        window?.addFlags(WindowManager.LayoutParams.FLAG_SECURE)
        val autofill = view.importantForAutofill
        view.importantForAutofill = View.IMPORTANT_FOR_AUTOFILL_NO_EXCLUDE_DESCENDANTS
        onDispose {
            view.importantForAutofill = autofill
            window?.clearFlags(WindowManager.LayoutParams.FLAG_SECURE)
        }
    }
}

@StringRes
private fun KeyName.label(): Int =
    when (this) {
        KeyName.WDGWARS -> R.string.keys_wdgwars
        KeyName.WIGLE_NAME -> R.string.keys_wigle_name
        KeyName.WIGLE_TOKEN -> R.string.keys_wigle_token
    }

// Previews: every mask is invented.

private val NoKeysActions = KeysActions(onSet = { _, _ -> }, onAskClear = {}, onConfirmClear = {}, onCancelClear = {})

private val OneKeySaved = KeysShown(wdgwars = "abc••••••456", wigleName = null, wigleToken = null)

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ApiKeysOneSetPreview() {
    PreviewFrame {
        ApiKeysPage(keys = OneKeySaved, clearConfirm = null, actions = NoKeysActions, onBack = {})
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ApiKeysClearConfirmPreview() {
    PreviewFrame {
        ApiKeysPage(keys = OneKeySaved, clearConfirm = KeyName.WDGWARS, actions = NoKeysActions, onBack = {})
    }
}
