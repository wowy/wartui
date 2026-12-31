package racing.deadbear.wartui.ui.scan

import androidx.annotation.StringRes
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.FlowRow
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
import androidx.compose.ui.res.pluralStringResource
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.BluetoothTotals
import racing.deadbear.wartui.core.CellTotals
import racing.deadbear.wartui.core.LocationRemedy
import racing.deadbear.wartui.core.SourceTotal
import racing.deadbear.wartui.core.StartLock
import racing.deadbear.wartui.core.SummaryModel
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.WifiBandTotals
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BigCount
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ChannelBars
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.SampleBars
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.ui.toKit
import java.util.Locale
import racing.deadbear.wartui.core.Tone as CoreTone
import racing.deadbear.wartui.ui.kit.Tone as KitTone

/** The tags the emulator test finds the Scan tab's nodes by. */
object ScanTags {
    const val COUNT_WIFI = "scan_count_wifi"
    const val COUNT_BLUETOOTH = "scan_count_bluetooth"
    const val COUNT_CELLS = "scan_count_cells"
    const val START_WIFI_BT = "scan_start_wifi_bt"
    const val START_WITHOUT_FIX = "scan_start_without_fix"
    const val ALLOW_BLUETOOTH = "scan_allow_bluetooth"
    const val STOP = "scan_stop"
    const val SUMMARY_REASON = "scan_summary_reason"
    const val SUMMARY_FILE = "scan_summary_file"
    const val SUMMARY_BANDS = "scan_summary_bands"
    const val SUMMARY_WIFI_SIGHTINGS = "scan_summary_wifi_sightings"
    const val SUMMARY_BLUETOOTH_SIGHTINGS = "scan_summary_bluetooth_sightings"
    const val SUMMARY_CELLS = "scan_summary_cells"
    const val SUMMARY_CELL_SIGHTINGS = "scan_summary_cell_sightings"
    const val UPLOAD = "scan_upload"
    const val UPLOAD_LOCK = "scan_upload_lock"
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
    onAllowBluetooth: () -> Unit,
    onStop: () -> Unit,
    onConfirmStop: () -> Unit,
    onCancelStop: () -> Unit,
    onUpload: () -> Unit,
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
                state.noDevice?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
                state.remedy?.let { Remedy(it, onRemedy) }
                if (state.allowBluetooth) AllowBluetooth(onAllowBluetooth)
                Starts(state.startLock, onStartWifi, onStartWifiBt)
                BlockButton(text = stringResource(R.string.scan_open_device), onClick = onOpenDevice)
            }

            is ScanUiState.Idle -> {
                StatusLine(state.headline)
                StatusLine(state.position)
                state.remedy?.let { Remedy(it, onRemedy) }
                if (state.allowBluetooth) AllowBluetooth(onAllowBluetooth)
                Starts(state.startLock, onStartWifi, onStartWifiBt)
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
                state.noDevice?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
                state.remedy?.let { Remedy(it, onRemedy) }
                if (state.allowBluetooth) AllowBluetooth(onAllowBluetooth)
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
                if (state.allowBluetooth) AllowBluetooth(onAllowBluetooth)
                state.foregroundOnly?.let { ForegroundOnly(it) }
                StopButton(onStop)
                if (state.confirmingStop) StopConfirm(onConfirmStop, onCancelStop)
            }

            ScanUiState.Stopping -> {
                StatusLine(stringResource(R.string.scan_stopping), KitTone.Hint)
            }

            is ScanUiState.Summary -> {
                state.report?.let {
                    Report(it.capture)
                    Upload(it.upload, onUpload)
                }
                BlockButton(
                    text = stringResource(R.string.scan_done),
                    onClick = onDone,
                    modifier = Modifier.testTag(ScanTags.DONE),
                )
            }
        }
    }
}

/** Both STARTs, with why they are locked over them, or under each its own reason where the two differ. */
@Composable
private fun Starts(
    lock: StartLock,
    onStartWifi: () -> Unit,
    onStartWifiBt: () -> Unit,
) {
    val same = lock.wifi == lock.wifiBluetooth
    if (same) lock.wifi?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    Start(R.string.scan_start_wifi, lock.wifi, saysWhy = !same, onStartWifi)
    Start(R.string.scan_start_wifi_bt, lock.wifiBluetooth, saysWhy = !same, onStartWifiBt, Modifier.testTag(ScanTags.START_WIFI_BT))
}

/** One START, dim while [lock] holds, with the reason under it when [saysWhy]. */
@Composable
private fun Start(
    @StringRes text: Int,
    lock: TextLine?,
    saysWhy: Boolean,
    onStart: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(verticalArrangement = Arrangement.spacedBy(4.dp)) {
        BlockButton(text = stringResource(text), onClick = onStart, modifier = modifier, enabled = lock == null)
        if (saysWhy) lock?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    }
}

/**
 * A running capture: the counts first and biggest, then the channels, the nodes or that there is no
 * device, each receiver on the phone and what to know.
 */
@Composable
private fun Scanning(state: ScanUiState.Scanning) {
    Row(modifier = Modifier.fillMaxWidth(), verticalAlignment = Alignment.CenterVertically) {
        StatusLine(state.headline, Modifier.weight(1f))
        state.elapsedS?.let { StatusLine(clock(it), KitTone.Text) }
    }
    Counts(state.uniqueWifi, state.uniqueBluetooth)
    state.uniqueCells?.let { CellCount(it) }
    ChannelBars(state.bars)
    state.nodesLine?.let { StatusLine(it) }
    state.noDevice?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    state.sources.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
    state.first?.let { first -> Told(first, state.more) }
}

/** The unique counts. A null [bluetooth] draws no count. On a narrow screen the second wraps under, never cut. */
@Composable
private fun Counts(
    wifi: ULong,
    bluetooth: ULong?,
) {
    FlowRow(
        modifier = Modifier.fillMaxWidth(),
        horizontalArrangement = Arrangement.spacedBy(24.dp),
        verticalArrangement = Arrangement.spacedBy(8.dp),
    ) {
        BigCount(
            value = stringResource(R.string.scan_count, wifi.toLong()),
            caption = stringResource(R.string.scan_count_wifi),
            modifier = Modifier.testTag(ScanTags.COUNT_WIFI),
        )
        bluetooth?.let {
            BigCount(
                value = stringResource(R.string.scan_count, it.toLong()),
                caption = stringResource(R.string.scan_count_bluetooth),
                modifier = Modifier.testTag(ScanTags.COUNT_BLUETOOTH),
            )
        }
    }
}

/** The cell towers the phone heard, a line and never a big count: the APs and BLE stay the glance. */
@Composable
private fun CellCount(cells: ULong) {
    val quantity = cells.coerceAtMost(Int.MAX_VALUE.toULong()).toInt()
    StatusLine(
        text = pluralStringResource(R.plurals.scan_cells, quantity, cells.toLong()),
        tone = KitTone.Text,
        modifier = Modifier.testTag(ScanTags.COUNT_CELLS),
    )
}

/**
 * What a stopped capture heard, then its file and rows. Without Bluetooth, no Bluetooth line shows,
 * and with nothing hearing cell towers, no cell line.
 */
@Composable
private fun Report(capture: SummaryModel) {
    capture.reason?.let {
        StatusLine(it, Modifier.testTag(ScanTags.SUMMARY_REASON), maxLines = Int.MAX_VALUE)
    }
    Counts(capture.uniqueWifi, capture.bluetooth?.unique)
    Bands(capture.uniqueWifiByBand)
    SummaryRow(R.string.scan_summary_time, clock(capture.elapsedS))
    SummaryRow(
        R.string.scan_summary_wifi_sightings,
        number(capture.wifiSightings),
        Modifier.testTag(ScanTags.SUMMARY_WIFI_SIGHTINGS),
    )
    capture.bluetooth?.let {
        SummaryRow(
            R.string.scan_summary_bluetooth_sightings,
            number(it.sightings),
            Modifier.testTag(ScanTags.SUMMARY_BLUETOOTH_SIGHTINGS),
        )
    }
    capture.cells?.let {
        SummaryRow(
            R.string.scan_summary_cells,
            stringResource(R.string.scan_count, it.unique.toLong()),
            Modifier.testTag(ScanTags.SUMMARY_CELLS),
        )
        SummaryRow(
            R.string.scan_summary_cell_sightings,
            number(it.sightings),
            Modifier.testTag(ScanTags.SUMMARY_CELL_SIGHTINGS),
        )
    }
    capture.sources.forEach { SummaryRow(it.name, it.line.text, tone = it.line.tone.toKit()) }
    SummaryRow(R.string.scan_summary_file, capture.file, Modifier.testTag(ScanTags.SUMMARY_FILE))
    SummaryRow(R.string.scan_summary_written, number(capture.written))
    SummaryRow(R.string.scan_summary_dropped, number(capture.dropped))
}

/** The unique APs per band, a band with none included. A band that does not fit wraps whole. */
@Composable
private fun Bands(bands: WifiBandTotals) {
    FlowRow(
        modifier = Modifier.fillMaxWidth().testTag(ScanTags.SUMMARY_BANDS),
        horizontalArrangement = Arrangement.spacedBy(16.dp),
    ) {
        StatusLine(stringResource(R.string.scan_band_24, bands.ghz24.toLong()), KitTone.Text)
        StatusLine(stringResource(R.string.scan_band_5, bands.ghz5.toLong()), KitTone.Text)
        StatusLine(stringResource(R.string.scan_band_6, bands.ghz6.toLong()), KitTone.Text)
    }
}

/** The way to the Captures tab's upload sheet, with why it is locked under it. */
@Composable
private fun Upload(
    upload: SummaryUpload,
    onUpload: () -> Unit,
) {
    BlockButton(
        text = stringResource(R.string.scan_upload),
        onClick = onUpload,
        modifier = Modifier.testTag(ScanTags.UPLOAD),
        enabled = upload == SummaryUpload.Open,
    )
    when (upload) {
        SummaryUpload.Open, SummaryUpload.Unlisted -> {}

        is SummaryUpload.Locked -> {
            StatusLine(upload.reason, Modifier.testTag(ScanTags.UPLOAD_LOCK), maxLines = Int.MAX_VALUE)
        }
    }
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

/** Why a WIFI + BT capture with `phone Bluetooth` on records no Bluetooth, and the way to allow it. */
@Composable
private fun AllowBluetooth(onAllow: () -> Unit) {
    StatusLine(stringResource(R.string.scan_bluetooth_not_allowed), KitTone.Warning, maxLines = Int.MAX_VALUE)
    BlockButton(
        text = stringResource(R.string.device_allow_bluetooth),
        onClick = onAllow,
        modifier = Modifier.testTag(ScanTags.ALLOW_BLUETOOTH),
    )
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
) = SummaryRow(stringResource(label), value, modifier)

/** A value beside its label, or under it where the two do not fit on a line. */
@Composable
private fun SummaryRow(
    label: String,
    value: String,
    modifier: Modifier = Modifier,
    tone: KitTone = KitTone.Text,
) {
    FlowRow(modifier = Modifier.fillMaxWidth(), horizontalArrangement = Arrangement.spacedBy(12.dp)) {
        StatusLine(label, KitTone.Hint)
        StatusLine(value, tone, modifier, maxLines = Int.MAX_VALUE)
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

private val Unlocked = StartLock(wifi = null, wifiBluetooth = null)

private val SampleScanning =
    ScanUiState.Scanning(
        headline = line("scan wifi + bt", CoreTone.OK),
        elapsedS = 3723UL,
        uniqueWifi = 1204UL,
        uniqueBluetooth = 312UL,
        uniqueCells = null,
        bars = SampleBars,
        nodesLine = line("13 of 14 ok   N4 stale", CoreTone.WARNING),
        noDevice = null,
        sources = emptyList(),
        allowBluetooth = false,
        first = line("N4 stale", CoreTone.FAULT),
        more = listOf(line("device a minor apart", CoreTone.HINT), line("receiver cold start", CoreTone.HINT)),
        confirmingStop = false,
        foregroundOnly = null,
    )

private val SampleNoDevice =
    ScanUiState.NoBridge(
        noDevice = line("no device connected: this phone's radios only", CoreTone.HINT),
        startLock = Unlocked,
        remedy = null,
        allowBluetooth = false,
    )

private val BluetoothOffLock = line("turn on phone Bluetooth in Settings, or connect a device", CoreTone.WARNING)

/** Both of the phone's grants refused, with `phone Bluetooth` on. */
private val SampleIdleRefused =
    ScanUiState.Idle(
        headline = line("idle - 13 of 14 nodes ready"),
        position = line("pos none: location permission refused", CoreTone.WARNING),
        startLock = Unlocked,
        remedy = LocationRemedy.GRANT,
        allowBluetooth = true,
    )

private val SampleScanningRefused =
    SampleScanning.copy(
        uniqueBluetooth = 0UL,
        sources = listOf(line("phone Bluetooth not allowed", CoreTone.WARNING)),
        allowBluetooth = true,
    )

private val SampleReport =
    SummaryModel(
        file = "wartui-2026-12-08-14-22-33.db",
        written = 857522UL,
        dropped = 0UL,
        reason = null,
        elapsedS = 3723UL,
        uniqueWifi = 16612UL,
        uniqueWifiByBand = WifiBandTotals(ghz24 = 9707UL, ghz5 = 5824UL, ghz6 = 844UL),
        wifiSightings = 812345UL,
        bluetooth = BluetoothTotals(unique = 5824UL, sightings = 45210UL),
        sources =
            listOf(
                SourceTotal("phone Wi-Fi", line("1,204 sightings")),
                SourceTotal("phone cell", line("431 sightings")),
            ),
        cells = CellTotals(unique = 87UL, sightings = 431UL),
    )

private val SampleWifiReport =
    SampleReport.copy(
        written = 812345UL,
        uniqueWifiByBand = SampleReport.uniqueWifiByBand.copy(ghz6 = 0UL),
        bluetooth = null,
        sources = emptyList(),
        cells = null,
    )

@Composable
private fun SummaryPreview(
    capture: SummaryModel,
    upload: SummaryUpload = SummaryUpload.Open,
) = ScanPreview(ScanUiState.Summary(SummaryReport(capture, upload)))

@Composable
private fun ScanPreview(state: ScanUiState) {
    PreviewFrame {
        ScanScreen(
            state = state,
            onStartWifi = {},
            onStartWifiBt = {},
            onStartWithoutFix = {},
            onRemedy = {},
            onAllowBluetooth = {},
            onStop = {},
            onConfirmStop = {},
            onCancelStop = {},
            onUpload = {},
            onDone = {},
            onOpenDevice = {},
        )
    }
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanNoDevicePreview() {
    ScanPreview(SampleNoDevice)
}

/** `phone Bluetooth` off: START WIFI + BT alone is locked, and says why under it. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanNoDeviceLocksDifferPreview() {
    ScanPreview(SampleNoDevice.copy(startLock = StartLock(wifi = null, wifiBluetooth = BluetoothOffLock)))
}

/** At 320 dp and a large font, with location refused and the locks apart. */
@Preview(widthDp = 320, heightDp = 860, fontScale = 1.3f)
@Composable
private fun ScanNoDeviceLargeFontPreview() {
    ScanPreview(
        SampleNoDevice.copy(
            startLock = StartLock(wifi = null, wifiBluetooth = BluetoothOffLock),
            remedy = LocationRemedy.GRANT,
        ),
    )
}

/** No radio of the phone's is switched on: no scan could start without a device. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanNoDeviceLockedPreview() {
    val why = line("turn on phone Wi-Fi or phone cell in Settings, or connect a device", CoreTone.WARNING)
    ScanPreview(SampleNoDevice.copy(noDevice = null, startLock = StartLock(why, why)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanConnectingPreview() {
    val why =
        line(
            "the device has not answered yet: to scan with this phone's radios only, tap CANCEL on the Device tab first",
            CoreTone.WARNING,
        )
    ScanPreview(SampleNoDevice.copy(noDevice = null, startLock = StartLock(why, why)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdlePreview() {
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 13 of 14 nodes ready"),
            position = line("pos (phone) ±4 m", CoreTone.OK),
            startLock = Unlocked,
            remedy = null,
            allowBluetooth = false,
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
            startLock = Unlocked,
            remedy = LocationRemedy.GRANT,
            allowBluetooth = false,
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
            startLock = Unlocked,
            remedy = LocationRemedy.PRECISE,
            allowBluetooth = false,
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
            startLock = line("no node is ready", CoreTone.WARNING).let { StartLock(it, it) },
            remedy = null,
            allowBluetooth = false,
        ),
    )
}

/** The saved excluded list cannot be read, so neither scan can start. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdleListUnreadPreview() {
    val why = line("the excluded ssids could not be read: start a new list in Settings", CoreTone.WARNING)
    ScanPreview(
        ScanUiState.Idle(
            headline = line("idle - 14 of 14 nodes ready"),
            position = line("pos none", CoreTone.WARNING),
            startLock = StartLock(why, why),
            remedy = null,
            allowBluetooth = false,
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
            noDevice = null,
            remedy = null,
            allowBluetooth = false,
            confirmingStop = false,
            foregroundOnly = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitNoDevicePreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix from the phone yet", CoreTone.WARNING),
            waitedS = 42UL,
            noDevice = line("no device: this phone's radios only", CoreTone.HINT),
            remedy = null,
            allowBluetooth = false,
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
            noDevice = null,
            remedy = LocationRemedy.GRANT,
            allowBluetooth = false,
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
            noDevice = null,
            remedy = null,
            allowBluetooth = false,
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
            noDevice = null,
            remedy = LocationRemedy.TURN_ON,
            allowBluetooth = false,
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

/** At 320 dp, the narrowest phone the app supports. */
@Preview(widthDp = 320, heightDp = 860)
@Composable
private fun ScanScanningNarrowPreview() {
    ScanPreview(SampleScanning)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningNoDevicePreview() {
    ScanPreview(
        SampleScanning.copy(
            uniqueCells = 12UL,
            nodesLine = null,
            noDevice = line("no device: this phone's radios only", CoreTone.HINT),
            sources =
                listOf(
                    line("phone Wi-Fi 1,204", CoreTone.OK),
                    line("phone Bluetooth 312", CoreTone.OK),
                    line("phone cell 31", CoreTone.OK),
                ),
            first = null,
            more = emptyList(),
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningSourcesPreview() {
    ScanPreview(
        SampleScanning.copy(
            uniqueCells = 12UL,
            sources =
                listOf(
                    line("phone Wi-Fi 1,204", CoreTone.OK),
                    line("phone Bluetooth can't scan: Bluetooth or location is off", CoreTone.WARNING),
                    line("phone cell 31", CoreTone.OK),
                ),
        ),
    )
}

/** At 320 dp and a large font, a single cell, with the phone unable to hear more. */
@Preview(widthDp = 320, heightDp = 860, fontScale = 1.3f)
@Composable
private fun ScanScanningCellLargeFontPreview() {
    ScanPreview(
        SampleScanning.copy(
            uniqueCells = 1UL,
            sources = listOf(line("phone cell can't scan: airplane mode is on or location is off", CoreTone.WARNING)),
        ),
    )
}

/** `phone Bluetooth` is on without the grant, after a refusal. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanIdleAllowBluetoothPreview() {
    ScanPreview(SampleIdleRefused.copy(position = line("pos (phone) ±4 m", CoreTone.OK), remedy = null))
}

/** At 320 dp and a large font, both grants missing: the Bluetooth line wraps, and both STARTs stay on the page. */
@Preview(widthDp = 320, heightDp = 860, fontScale = 1.3f)
@Composable
private fun ScanIdleAllowBluetoothLargeFontPreview() {
    ScanPreview(SampleIdleRefused)
}

/** Both grants missing: location's button comes first. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanFixWaitAllowBluetoothPreview() {
    ScanPreview(
        ScanUiState.FixWait(
            line = line("no fix from the phone yet", CoreTone.WARNING),
            waitedS = 42UL,
            noDevice = null,
            remedy = LocationRemedy.GRANT,
            allowBluetooth = true,
            confirmingStop = false,
            foregroundOnly = null,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningAllowBluetoothPreview() {
    ScanPreview(SampleScanningRefused)
}

/** At 320 dp and a large font. */
@Preview(widthDp = 320, heightDp = 900, fontScale = 1.3f)
@Composable
private fun ScanScanningAllowBluetoothLargeFontPreview() {
    ScanPreview(SampleScanningRefused)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanScanningWifiPreview() {
    ScanPreview(SampleScanning.copy(headline = line("scan wifi", CoreTone.OK), uniqueBluetooth = null))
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

/** Every line a summary can hold but a reason: both radios, the cell towers, and receivers on the phone. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryPreview() {
    SummaryPreview(SampleReport)
}

/** At 320 dp and a large font, the counts, the bands and the longest rows wrap rather than cut off. */
@Preview(widthDp = 320, heightDp = 1200, fontScale = 1.3f)
@Composable
private fun ScanSummaryLargeFontPreview() {
    SummaryPreview(SampleReport)
}

/** At 320 dp, the narrowest phone the app supports. */
@Preview(widthDp = 320, heightDp = 860)
@Composable
private fun ScanSummaryNarrowPreview() {
    SummaryPreview(SampleReport)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryWifiPreview() {
    SummaryPreview(SampleWifiReport)
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryReasonPreview() {
    SummaryPreview(SampleReport.copy(reason = line("stopped: storage nearly full, 254 MB free", CoreTone.WARNING)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryLockedPreview() {
    SummaryPreview(SampleReport, SummaryUpload.Locked(line("test data", CoreTone.HINT)))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummarySourceWarningPreview() {
    val refused = SourceTotal("phone Wi-Fi", line("1,204 sightings, not allowed", CoreTone.WARNING))
    SummaryPreview(SampleReport.copy(sources = listOf(refused)))
}

/** The model carries no report: there is nothing to show or upload. */
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun ScanSummaryNoReportPreview() {
    ScanPreview(ScanUiState.Summary(report = null))
}
