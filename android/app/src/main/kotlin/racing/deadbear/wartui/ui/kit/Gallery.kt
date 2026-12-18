package racing.deadbear.wartui.ui.kit

import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.painterResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * Every kit component on one page, with fixed sample data: what a reviewer reads to judge the
 * look. The sample text is sample data, not the app's wording.
 */
@Composable
fun Gallery(modifier: Modifier = Modifier) {
    var tab by remember { mutableStateOf(Tab.Scan) }
    var remembered by remember { mutableStateOf(true) }
    var distance by remember { mutableStateOf(100) }
    Column(
        modifier =
            modifier
                .fillMaxWidth()
                .background(WartuiTheme.colors.ground)
                .verticalScroll(rememberScrollState()),
    ) {
        Column(
            modifier = Modifier.padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(16.dp),
        ) {
            Wordmark(Mark.Wartui)
            Row(horizontalArrangement = Arrangement.spacedBy(24.dp)) {
                BigCount(value = "~1,204", caption = "unique APs", tone = Tone.Ok)
                BigCount(value = "~312", caption = "unique BLE")
            }
            TitledBox(title = "nodes: 12 ok, 1 stale", modifier = Modifier.fillMaxWidth()) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    Row(horizontalArrangement = Arrangement.spacedBy(8.dp)) {
                        NodeTile(label = "N1", tone = Tone.Ok, state = "alive", modifier = Modifier.weight(1f))
                        NodeTile(label = "N2", tone = Tone.Notice, state = "rebooted", modifier = Modifier.weight(1f))
                        NodeTile(label = "N3", tone = Tone.Warning, state = "stale", modifier = Modifier.weight(1f))
                        NodeTile(label = "N4", tone = Tone.Fault, state = "silent", modifier = Modifier.weight(1f))
                        EmptyNodeTile(label = "N5", modifier = Modifier.weight(1f))
                    }
                    StatusLine("gps ok 9 sats", Tone.Ok)
                    StatusLine("N7 rebooted x1", Tone.Notice)
                    StatusLine("waiting for a second node", Tone.Warning)
                    StatusLine("all nodes silent", Tone.Fault)
                }
            }
            TitledBox(title = "channels", modifier = Modifier.fillMaxWidth()) {
                ChannelBars(SampleBars)
            }
            TitledBox(title = "map", modifier = Modifier.fillMaxWidth()) {
                Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
                    HeatLegend()
                    MapButton(text = "LAYERS", onClick = {})
                    MapNote(title = "Synthetic Gang", line = "12 APs", modifier = Modifier.fillMaxWidth())
                }
            }
            TitledBox(title = "settings", modifier = Modifier.fillMaxWidth()) {
                StepperRow(label = "dwell", value = "250 ms", onDecrease = {}, onIncrease = {})
                StepperRow(
                    label = "channels",
                    value = "1-13",
                    onDecrease = {},
                    onIncrease = {},
                    lockReason = "set while the capture runs",
                )
                SwitchRow(label = "remember this device", on = remembered, onToggle = { remembered = it })
                SegmentedChoice(
                    label = "keep for offline",
                    options = listOf(Choice(50, "50 mi"), Choice(100, "100 mi"), Choice(250, "250 mi")),
                    chosen = distance,
                    onChoose = { distance = it },
                )
            }
            BlockButton(text = "Start capture", onClick = {})
            BlockButton(text = "Format SD card", onClick = {}, destructive = true)
            SquareButton(icon = painterResource(R.drawable.gear), label = "settings", onClick = {})
            ConfirmSheetContent(
                line = "Format the SD card? Its captures are lost.",
                yes = stringResource(R.string.confirm_yes),
                no = stringResource(R.string.confirm_no),
                destructive = true,
                onYes = {},
                onNo = {},
            )
            Wordmark(Mark.DeadBearRacing)
        }
        ActionBar(visible = true) {
            BlockButton(text = "Apply", onClick = {}, modifier = Modifier.weight(1f))
            BlockButton(text = "Discard", onClick = {}, modifier = Modifier.weight(1f))
        }
        TabBar(selected = tab, onSelect = { tab = it })
    }
}

@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun GalleryPreview() {
    WartuiTheme { Gallery() }
}

/** A component preview's frame: the theme, the ground, and room around it. */
@Composable
internal fun PreviewFrame(content: @Composable ColumnScope.() -> Unit) {
    WartuiTheme {
        Column(
            modifier =
                Modifier
                    .fillMaxWidth()
                    .background(WartuiTheme.colors.ground)
                    .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
            content = content,
        )
    }
}
