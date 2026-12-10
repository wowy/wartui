package racing.deadbear.wartui.ui.settings

import android.view.View
import android.view.WindowManager
import androidx.activity.compose.LocalActivity
import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.key
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.input.ImeAction
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.PasswordVisualTransformation
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeyState
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.Tone
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The API keys page: each key's state, a field to type a new one, SET and CLEAR.
 *
 * A key's text lives only in its field, and leaves it for the app core on SET. The field is held
 * in a plain `remember`, never `rememberSaveable`, so no key reaches the saved-state Bundle that
 * Android writes when it stops the app. The fields are password fields with no suggestions, and
 * while the page shows, the window takes no screenshot and no recents thumbnail and offers
 * nothing to autofill.
 */
@Composable
fun ApiKeysPage(
    keys: KeysShown,
    onSet: (KeyName, String) -> Unit,
    onClear: (KeyName) -> Unit,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    SecureWindow()
    SettingsPage(title = stringResource(R.string.settings_api_keys), onBack = onBack, modifier = modifier) {
        KeyName.entries.forEach { name ->
            key(name) { KeyBox(name, keys.state(name), onSet, onClear) }
        }
        Text(text = stringResource(R.string.keys_line), color = WartuiTheme.colors.hint, style = WartuiTheme.type.small)
    }
}

@Composable
private fun KeyBox(
    name: KeyName,
    state: KeyState,
    onSet: (KeyName, String) -> Unit,
    onClear: (KeyName) -> Unit,
) {
    var text by remember { mutableStateOf("") }
    Column(modifier = Modifier.padding(bottom = 12.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
            Text(
                text = stringResource(name.label()),
                modifier = Modifier.weight(1f),
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
            )
            StatusLine(stringResource(state.word()), state.tone())
        }
        EntryField(
            value = text,
            onValueChange = { text = it },
            keyboardOptions =
                KeyboardOptions(
                    capitalization = KeyboardCapitalization.None,
                    autoCorrectEnabled = false,
                    keyboardType = KeyboardType.Password,
                    imeAction = ImeAction.Done,
                ),
            visualTransformation = PasswordVisualTransformation(),
        )
        Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
            BlockButton(
                text = stringResource(R.string.keys_set),
                onClick = {
                    onSet(name, text)
                    text = ""
                },
                modifier = Modifier.weight(1f),
                enabled = text.isNotBlank(),
            )
            BlockButton(
                text = stringResource(R.string.keys_clear),
                onClick = { onClear(name) },
                modifier = Modifier.weight(1f),
                enabled = state.clears(),
            )
        }
    }
}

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

private fun KeysShown.state(name: KeyName): KeyState =
    when (name) {
        KeyName.WDGWARS -> wdgwars
        KeyName.WIGLE_NAME -> wigleName
        KeyName.WIGLE_TOKEN -> wigleToken
    }

@StringRes
private fun KeyName.label(): Int =
    when (this) {
        KeyName.WDGWARS -> R.string.keys_wdgwars
        KeyName.WIGLE_NAME -> R.string.keys_wigle_name
        KeyName.WIGLE_TOKEN -> R.string.keys_wigle_token
    }

@StringRes
private fun KeyState.word(): Int =
    when (this) {
        KeyState.NOT_SET -> R.string.key_not_set
        KeyState.SET -> R.string.key_set
        KeyState.CHANGED -> R.string.key_changed
        KeyState.CLEARED -> R.string.key_cleared
    }

/** A staged change reads apart from a saved key, as a change to apply. */
private fun KeyState.tone(): Tone =
    when (this) {
        KeyState.NOT_SET -> Tone.Hint
        KeyState.SET -> Tone.Ok
        KeyState.CHANGED, KeyState.CLEARED -> Tone.Notice
    }

/** CLEAR has a key to clear: one saved, or one staged. */
private fun KeyState.clears(): Boolean =
    when (this) {
        KeyState.SET, KeyState.CHANGED -> true
        KeyState.NOT_SET, KeyState.CLEARED -> false
    }

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ApiKeysMixedPreview() {
    PreviewFrame {
        ApiKeysPage(
            keys = KeysShown(KeyState.SET, KeyState.CHANGED, KeyState.CLEARED),
            onSet = { _, _ -> },
            onClear = {},
            onBack = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ApiKeysNonePreview() {
    PreviewFrame {
        ApiKeysPage(keys = KeysShown(KeyState.NOT_SET, KeyState.NOT_SET, KeyState.NOT_SET), onSet = { _, _ -> }, onClear = {}, onBack = {})
    }
}
