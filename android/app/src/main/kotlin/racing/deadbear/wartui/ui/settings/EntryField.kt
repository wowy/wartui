package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.text.BasicSecureTextField
import androidx.compose.foundation.text.BasicTextField
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.foundation.text.input.TextFieldDecorator
import androidx.compose.foundation.text.input.TextFieldLineLimits
import androidx.compose.foundation.text.input.TextFieldState
import androidx.compose.foundation.text.input.TextObfuscationMode
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.graphics.SolidColor
import androidx.compose.ui.semantics.editableText
import androidx.compose.ui.semantics.inputText
import androidx.compose.ui.semantics.semantics
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** A one-line field in a rule, as the kit draws a box, showing [hint] while it is empty. */
@Composable
internal fun EntryField(
    state: TextFieldState,
    modifier: Modifier = Modifier,
    hint: String? = null,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
) {
    val colors = WartuiTheme.colors
    BasicTextField(
        state = state,
        modifier = modifier.fillMaxWidth(),
        textStyle = WartuiTheme.type.body.copy(color = colors.text),
        keyboardOptions = keyboardOptions,
        lineLimits = TextFieldLineLimits.SingleLine,
        cursorBrush = SolidColor(colors.text),
        decorator = entryBox(state, hint),
    )
}

/**
 * An [EntryField] for a secret, drawn the same. Each character shows as a bullet from the first
 * keystroke: [TextObfuscationMode.Hidden] rather than the default, which follows the phone's "Show
 * passwords" and usually reveals the last character typed. The field refuses copy and cut, and
 * reads to accessibility as a password of bullets, one per UTF-16 unit, as its cursor counts.
 */
@Composable
internal fun SecureEntryField(
    state: TextFieldState,
    modifier: Modifier = Modifier,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
) {
    val colors = WartuiTheme.colors
    val bullets = AnnotatedString("•".repeat(state.text.length))
    BasicSecureTextField(
        state = state,
        // BasicSecureTextField's own semantics carry the plaintext, so bullets replace them. The
        // caller's modifier is outer, so its values win on the node; SettingsFieldsTest guards it.
        modifier =
            modifier.fillMaxWidth().semantics {
                editableText = bullets
                inputText = bullets
            },
        textStyle = WartuiTheme.type.body.copy(color = colors.text),
        keyboardOptions = keyboardOptions,
        cursorBrush = SolidColor(colors.text),
        decorator = entryBox(state, hint = null),
        textObfuscationMode = TextObfuscationMode.Hidden,
        textObfuscationCharacter = '•',
    )
}

/** The rule both fields are drawn in, so a secret's field looks like any other. */
private fun entryBox(
    state: TextFieldState,
    hint: String?,
): TextFieldDecorator =
    TextFieldDecorator { field ->
        val colors = WartuiTheme.colors
        Box(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .heightIn(min = 48.dp)
                    .border(WartuiTheme.rule, colors.dim, WartuiTheme.shape)
                    .padding(horizontal = 12.dp),
            contentAlignment = Alignment.CenterStart,
        ) {
            if (state.text.isEmpty() && hint != null) Text(text = hint, color = colors.dim, style = WartuiTheme.type.body)
            field()
        }
    }
