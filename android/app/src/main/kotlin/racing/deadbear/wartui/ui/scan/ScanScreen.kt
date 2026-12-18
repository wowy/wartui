package racing.deadbear.wartui.ui.scan

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.platform.testTag
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BigCount
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ChannelBar
import racing.deadbear.wartui.ui.kit.ChannelBars
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.theme.WartuiTheme
import java.util.Locale
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** The tags the emulator test finds the Scan tab's nodes by. */
object ScanTags {
    const val COUNT_WIFI = "scan_count_wifi"
    const val START_WIFI_BT = "scan_start_wifi_bt"
    const val START_WITHOUT_FIX = "scan_start_without_fix"
    const val STOP = "scan_stop"
    const val SUMMARY_REASON = "scan_summary_reason"
    const val SUMMARY_FILE = "scan_summary_file"
    const val DONE = "scan_done"
    const val FOREGROUND_ONLY = "scan_foreground_only"
}

/**
 * The Scan tab, drawn from [state]. It holds no state but whether the "+N" list is open; the stop
 * confirmation is up while [state] says so.
 */
@Composable
fun ScanScreen(
    state: ScanUiState,
    onStartWifi: () -> Unit,
    onStartWifiBt: () -> Unit,
    onStartWithoutFix: () -> Unit,
    onRemedy: () -> Unit,
    onStop: () -> Unit,
    onConfirmStop: () -> Unit,
    onCancelStop: () -> Unit,
    onDone: () -> Unit,
    onOpenDevice: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        when (state) {
            is ScanUiState.NoBridge -> {
                StatusLine(state.headline)
                BlockButton(text = stringResource(R.string.scan_open_device), onClick = onOpenDevice)
            }

            is ScanUiState.Idle -> {
                StatusLine(state.headline)
                StatusLine(state.position)
                state.remedy?.let { Remedy(it, onRemedy) }
                state.startLock?.let { StatusLine(it) }
                val unlocked = state.startLock == null
                BlockButton(text = stringResource(R.string.scan_start_wifi), onClick = onStartWifi, enabled = unlocked)
                BlockButton(
                    text = stringResource(R.string.scan_start_wifi_bt),
                    onClick = onStartWifiBt,
                    modifier = Modifier.testTag(ScanTags.START_WIFI_BT),
                    enabled = unlocked,
                )
            }

            is ScanUiState.FixWait -> {
                // A sentence, not a status line: it wraps rather than cut off.
                Text(
                    text = stringResource(R.string.scan_fix_wait),
                    color = WartuiTheme.colors.warning,
                    style = WartuiTheme.type.body,
                )
                state.line?.let { StatusLine(it) }
                state.waitedS?.let { StatusLine(stringResource(R.string.scan_fix_waited, clock(it)), KitTone.Hint) }
                state.remedy?.let { Remedy(it, onRemedy) }
                BlockButton(
                    text = stringResource(R.string.scan_start_without_fix),
                    onClick = onStartWithoutFix,
                    modifier = Modifier.testTag(ScanTags.START_WITHOUT_FIX),
                )
                state.foregroundOnly?.let { ForegroundOnly(it) }
                StopButton(onStop)
                if (state.confirmingStop) StopConfirm(onConfirmStop, onCancelStop)
            }

            is ScanUiState.Scanning -> {
                Scanning(state)
                state.foregroundOnly?.let { ForegroundOnly(it) }
                StopButton(onStop)
                if (state.confirmingStop) StopConfirm(onConfirmStop, onCancelStop)
            }

            ScanUiState.Stopping -> {
                StatusLine(stringResource(R.string.scan_stopping), KitTone.Hint)
            }

            is ScanUiState.Summary -> {
                state.reason?.let {
                    StatusLine(it, Modifier.testTag(ScanTags.SUMMARY_REASON), maxLines = Int.MAX_VALUE)
                }
                state.file?.let {
                    SummaryRow(R.string.scan_summary_file, it, Modifier.testTag(ScanTags.SUMMARY_FILE))
                }
                state.written?.let { SummaryRow(R.string.scan_summary_written, number(it)) }
                state.dropped?.let { SummaryRow(R.string.scan_summary_dropped, number(it)) }
                BlockButton(
                    text = stringResource(R.string.scan_done),
                    onClick = onDone,
                    modifier = Modifier.testTag(ScanTags.DONE),
                )
            }
        }
    }
}

/**
 * A running capture: the counts first and biggest, then the channels, the nodes, each receiver
 * beside them and what to know.
 */
@Composable
private fun Scanning(state: ScanUiState.Scanning) {
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        StatusLine(state.headline, Modifier.weight(1f))
        state.elapsedS?.let { StatusLine(clock(it), KitTone.Text) }
    }
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(24.dp)) {
        BigCount(
            value = stringResource(R.string.scan_count, state.uniqueWifi.toLong()),
            caption = stringResource(R.string.scan_count_wifi),
            modifier = Modifier.testTag(ScanTags.COUNT_WIFI),
        )
        BigCount(
            value = stringResource(R.string.scan_count, state.uniqueBluetooth.toLong()),
            caption = stringResource(R.string.scan_count_bluetooth),
        )
    }
    ChannelBars(state.bars)
    StatusLine(state.nodesLine)
    state.sources.forEach { StatusLine(it) }
    state.first?.let { first -> Told(first, state.more) }
}

/** The first fault or note, and the rest behind a "+N" that opens them. */
@Composable
private fun Told(
    first: TextLine,
    more: List<TextLine>,
) {
    var open by rememberSaveable { mutableStateOf(false) }
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        StatusLine(first, Modifier.weight(1f))
        if (more.isNotEmpty()) {
            Text(
                text = stringResource(R.string.scan_more, more.size),
                modifier =
                    Modifier
                        .clickable(role = Role.Button) { open = !open }
                        .padding(horizontal = 12.dp, vertical = 8.dp),
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
            )
        }
    }
    if (open) more.forEach { StatusLine(it) }
}

/** The way back to the phone's location after it was refused or switched off. */
@Composable
private fun Remedy(
    remedy: LocationRemedy,
    onRemedy: () -> Unit,
) {
    val text =
        when (remedy) {
            LocationRemedy.GRANT -> R.string.scan_grant_location
            LocationRemedy.PRECISE -> R.string.scan_allow_precise_location
            LocationRemedy.TURN_ON -> R.string.scan_turn_on_location
        }
    BlockButton(text = stringResource(text), onClick = onRemedy)
}

/** The scan runs only while the app is in the foreground: the capture's service is not permitted or was refused. */
@Composable
private fun ForegroundOnly(why: ForegroundOnly) {
    val text =
        when (why) {
            ForegroundOnly.Ungranted -> R.string.scan_foreground_only
            ForegroundOnly.Refused -> R.string.scan_foreground_refused
        }
    StatusLine(
        text = stringResource(text),
        tone = KitTone.Warning,
        modifier = Modifier.testTag(ScanTags.FOREGROUND_ONLY),
        maxLines = Int.MAX_VALUE,
    )
}

@Composable
private fun StopButton(onStop: () -> Unit) {
    BlockButton(
        text = stringResource(R.string.scan_stop),
        onClick = onStop,
        modifier = Modifier.testTag(ScanTags.STOP),
    )
}

/** The stop's confirmation. A preview has no window for a sheet, so it draws the sheet's body in place. */
@Composable
private fun StopConfirm(
    onYes: () -> Unit,
    onNo: () -> Unit,
) {
    val line = stringResource(R.string.scan_stop_confirm)
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = line,
            yes = stringResource(R.string.confirm_yes),
            no = stringResource(R.string.confirm_no),
            destructive = false,
            onYes = onYes,
            onNo = onNo,
        )
    } else {
        ConfirmSheet(line = line, onYes = onYes, onNo = onNo)
    }
}

@Composable
private fun SummaryRow(
    @StringRes label: Int,
    value: String,
    modifier: Modifier = Modifier,
) {
    Row(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        StatusLine(stringResource(label), KitTone.Hint)
        StatusLine(value, KitTone.Text, modifier)
    }
}

/** A session's length as a clock reads it: `1:02:03`. */
internal fun clock(seconds: ULong): String {
    val total = seconds.toLong()
    return String.format(Locale.ROOT, "%d:%02d:%02d", total / 3600, total / 60 % 60, total % 60)
}

/** A count, grouped as the phone's locale groups digits. */
private fun number(count: ULong): String = String.format(Locale.getDefault(), "%,d", count.toLong())

// Previews: one per stage, from sample states. The text is sample data, not the app's wording.

private fun line(
    text: String,
    tone: CoreTone = CoreTone.TEXT,
) = TextLine(text, tone)

private val SampleScanning =
    ScanUiState.Scanning(
        headline = line("scan wifi + bt", CoreTone.OK),
        elapsedS = 3723UL,
        uniqueWifi = 1204UL,
        uniqueBluetooth = 312UL,
        bars =
            listOf(1 to 0.9f, 6 to 1f, 11 to 0.7f, 36 to 0.3f, 40 to 0.2f, 44 to 0.1f, 149 to 0.4f, 157 to 0.05f)
                .map { (channel, height) -> ChannelBar(channel.toString(), height) },
        nodesLine = line("13 of 14 ok   N4 stale", CoreTone.WARNING),
        sources = emptyList(),
        first = line("N4 stale", CoreTone.FAULT),
        more = listOf(line("device a minor apart", CoreTone.HINT), line("receiver cold start", CoreTone.HINT)),
        confirmingStop = false,
        foregroundOnly = null,
    )

@Composable
private fun ScanPreview(state: ScanUiState) {
    PreviewFrame {
        ScanScreen(
            state = state,
            onStartWifi = {},
            onStartWifiBt = {},
            onStartWithoutFix = {},
            onRemedy = {},
            onStop = {},
            onConfirmStop = {},
            onCancelStop = {},
            onDone = {},
            onOpenDevice = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanNoBridgePreview() {
    ScanPreview(ScanUiState.NoBridge(line("no device", CoreTone.HINT)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdlePreview() {
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 13 of 14 nodes ready"),
            position = line("pos (phone) ±4 m", CoreTone.OK),
            startLock = null,
            remedy = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdleRemedyPreview() {
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 13 of 14 nodes ready"),
            position = line("pos none: location permission refused", CoreTone.WARNING),
            startLock = null,
            remedy = LocationRemedy.GRANT,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdlePreciseRemedyPreview() {
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 13 of 14 nodes ready"),
            position = line("pos none: precise location needed", CoreTone.WARNING),
            startLock = null,
            remedy = LocationRemedy.PRECISE,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdleLockedPreview() {
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 0 of 14 nodes ready", CoreTone.WARNING),
            position = line("pos none", CoreTone.WARNING),
            startLock = line("no node is ready", CoreTone.WARNING),
            remedy = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitPreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix from the phone yet", CoreTone.WARNING),
            waitedS = 42UL,
            remedy = null,
            confirmingStop = false,
            foregroundOnly = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitForegroundOnlyPreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix from the phone yet", CoreTone.WARNING),
            waitedS = 42UL,
            remedy = LocationRemedy.GRANT,
            confirmingStop = false,
            foregroundOnly = ForegroundOnly.Ungranted,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitRefusedPreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix from the phone yet", CoreTone.WARNING),
            waitedS = 42UL,
            remedy = null,
            confirmingStop = false,
            foregroundOnly = ForegroundOnly.Refused,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitRemedyPreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix: the phone's location is off", CoreTone.WARNING),
            waitedS = 42UL,
            remedy = LocationRemedy.TURN_ON,
            confirmingStop = false,
            foregroundOnly = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningPreview() {
    ScanPreview(SampleScanning)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningSourcesPreview() {
    ScanPreview(
        SampleScanning.copy(
            sources =
                listOf(
                    line("phone Wi-Fi 1,204", CoreTone.OK),
                    line("phone Bluetooth not allowed", CoreTone.WARNING),
                ),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1100)
@Composable
private fun ScanScanningStopPreview() {
    ScanPreview(SampleScanning.copy(confirmingStop = true))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanStoppingPreview() {
    ScanPreview(ScanUiState.Stopping)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryPreview() {
    ScanPreview(
        ScanUiState.Summary(file = "wartui-2026-12-08-142233.db", written = 48211UL, dropped = 0UL, reason = null),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryReasonPreview() {
    ScanPreview(
        ScanUiState.Summary(
            file = "wartui-2026-12-08-142233.db",
            written = 48211UL,
            dropped = 0UL,
            reason = line("stopped: storage nearly full, 254 MB free", CoreTone.WARNING),
        ),
    )
}
