package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.selection.selectable
import androidx.compose.foundation.selection.selectableGroup
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** One of a [SegmentedChoice]'s options: the value it stands for, and its text. */
data class Choice<T>(
    val value: T,
    val text: String,
)

/**
 * One value picked from a few, under [label]: each option a bordered box in a row, the [chosen]
 * one filled. A choice read before its saved value is drawn dim, with [enabled] false, and takes
 * no tap, so the operator does not pick against a value about to change.
 */
@Composable
fun <T> SegmentedChoice(
    label: String,
    options: List<Choice<T>>,
    chosen: T,
    onChoose: (T) -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val colors = WartuiTheme.colors
    val rule = if (enabled) colors.text else colors.dim
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(8.dp)) {
        Text(text = label, color = rule, style = WartuiTheme.type.body)
        Row(
            modifier = Modifier.fillMaxWidth().selectableGroup(),
            horizontalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            options.forEach { option ->
                val selected = option.value == chosen
                Box(
                    modifier =
                        Modifier
                            .weight(1f)
                            .heightIn(min = 48.dp)
                            .border(WartuiTheme.rule, rule, WartuiTheme.shape)
                            .background(if (selected) rule else colors.ground, WartuiTheme.shape)
                            .selectable(
                                selected = selected,
                                enabled = enabled,
                                role = Role.RadioButton,
                                onClick = { onChoose(option.value) },
                            ),
                    contentAlignment = Alignment.Center,
                ) {
                    Text(
                        text = option.text,
                        color = if (selected) colors.onFill else rule,
                        style = WartuiTheme.type.body,
                        textAlign = TextAlign.Center,
                    )
                }
            }
        }
    }
}

private val SampleSizes = listOf(Choice(50, "50 MB"), Choice(100, "100 MB"), Choice(200, "200 MB"))

@Preview(widthDp = 360)
@Composable
private fun SegmentedChoicePreview() {
    PreviewFrame {
        SegmentedChoice(label = "saved streets", options = SampleSizes, chosen = 100, onChoose = {})
        SegmentedChoice(label = "saved streets", options = SampleSizes, chosen = 200, onChoose = {}, enabled = false)
    }
}
