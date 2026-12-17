package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.heightIn
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalInspectionMode
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.semantics.Role
import androidx.compose.ui.semantics.clearAndSetSemantics
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Units
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.ConfirmSheet
import racing.deadbear.wartui.ui.kit.ConfirmSheetContent
import racing.deadbear.wartui.ui.kit.Mark
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.StatusLine
import racing.deadbear.wartui.ui.kit.StepperRow
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.kit.Tone
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.core.Tone as CoreTone

/** What the Settings tab's taps call, each the ViewModel's action, or a page to open. */
data class SettingsActions(
    val onNudge: (SettingsRow, Byte) -> Unit,
    val onToggle: (SettingsRow) -> Unit,
    val onKeepScreenOn: (Boolean) -> Unit,
    val onVibrate: (Boolean) -> Unit,
    val onPhoneWifi: (Boolean) -> Unit,
    val onOpenThrottleScreen: () -> Unit,
    val onCloseThrottleSheet: () -> Unit,
    val onDistance: (Distance) -> Unit,
    val onTemperature: (Temperature) -> Unit,
    val onOpenMap: () -> Unit,
    val onOpenKeys: () -> Unit,
    val onOpenExcluded: () -> Unit,
    val onOpenLicenses: () -> Unit,
    val onFormatSd: () -> Unit,
    val onConfirmFormat: () -> Unit,
    val onCancelFormat: () -> Unit,
    val onApply: () -> Unit,
    val onDiscard: () -> Unit,
    val onShowSkippedMessages: () -> Unit,
)

/**
 * The Settings tab, drawn from [state]: the phone's settings first and the device's below, then
 * APPLY and DISCARD, and About. It holds no state: the format confirmation and the Wi-Fi scan
 * throttling sheet are up while [state] says so.
 */
@Composable
fun SettingsScreen(
    state: SettingsUiState,
    actions: SettingsActions,
    modifier: Modifier = Modifier,
) {
    Box(modifier = modifier.fillMaxSize()) {
        Column(
            modifier =
                Modifier
                    .fillMaxSize()
                    .verticalScroll(rememberScrollState())
                    .padding(16.dp),
            verticalArrangement = Arrangement.spacedBy(12.dp),
        ) {
            PhoneBox(state, actions)
            DeviceBox(state, actions)
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                BlockButton(
                    text = stringResource(R.string.settings_apply),
                    onClick = actions.onApply,
                    modifier = Modifier.weight(1f),
                    enabled = state.dirty,
                )
                BlockButton(
                    text = stringResource(R.string.settings_discard),
                    onClick = actions.onDiscard,
                    modifier = Modifier.weight(1f),
                    enabled = state.dirty,
                )
            }
            AboutBox(actions.onOpenLicenses)
        }
        state.formatConfirm?.let { line ->
            DestructiveConfirm(
                line = line.text,
                onYes = actions.onConfirmFormat,
                onNo = actions.onCancelFormat,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
        state.throttleSheet?.let { screen ->
            ThrottleSheet(
                screen = screen,
                onOpen = actions.onOpenThrottleScreen,
                onClose = actions.onCloseThrottleSheet,
                modifier = Modifier.align(Alignment.BottomCenter),
            )
        }
    }
}

@Composable
private fun PhoneBox(
    state: SettingsUiState,
    actions: SettingsActions,
) {
    val prefs = state.prefs
    // Until the saved values are read, the rows show the defaults, dim, and take no tap.
    val shown = prefs ?: PhonePrefsState()
    val loaded = prefs != null
    TitledBox(title = stringResource(R.string.settings_phone_title), modifier = Modifier.fillMaxWidth()) {
        state.phoneRows.forEach { ModelRow(it, actions) }
        SwitchRow(
            label = stringResource(R.string.settings_keep_screen_on),
            on = shown.keepScreenOn,
            onToggle = actions.onKeepScreenOn,
            enabled = loaded,
        )
        SwitchRow(
            label = stringResource(R.string.settings_vibrate),
            on = shown.vibrateOnLinkDrop,
            onToggle = actions.onVibrate,
            enabled = loaded,
        )
        PhoneWifiRow(shown.phoneWifi, loaded, state.throttleNote, actions.onPhoneWifi)
        UnitsRow(shown.units, loaded, actions.onDistance, actions.onTemperature)
        PageRow(stringResource(R.string.settings_map), actions.onOpenMap)
        PageRow(stringResource(R.string.settings_api_keys), actions.onOpenKeys)
        PageRow(stringResource(R.string.settings_excluded, state.excluded.size), actions.onOpenExcluded)
        SkippedMessagesButton(state.skippedMessages, actions.onShowSkippedMessages)
    }
}

/**
 * The phone's own Wi-Fi scans in each capture: the switch, what it adds, and the note while
 * Android's scan throttling holds the scans back.
 */
@Composable
private fun PhoneWifiRow(
    on: Boolean,
    loaded: Boolean,
    throttled: Boolean,
    onToggle: (Boolean) -> Unit,
) {
    Column(modifier = Modifier.padding(bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SwitchRow(label = stringResource(R.string.settings_phone_wifi), on = on, onToggle = onToggle, enabled = loaded)
        Text(
            text = stringResource(R.string.settings_phone_wifi_hint),
            color = WartuiTheme.colors.hint,
            style = WartuiTheme.type.small,
        )
        if (throttled) {
            StatusLine(
                text = stringResource(R.string.settings_phone_wifi_throttled),
                tone = Tone.Warning,
                maxLines = Int.MAX_VALUE,
            )
        }
    }
}

/**
 * Shows again every message saying why before Android's permission dialog that was answered NO
 * THANKS, the one way back from that answer. Grayed while none is skipped, so the operator sees it
 * is there before needing it.
 */
@Composable
private fun SkippedMessagesButton(
    skipped: Boolean,
    onClick: () -> Unit,
) {
    Column(modifier = Modifier.padding(top = 8.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        BlockButton(text = stringResource(R.string.settings_show_skipped), onClick = onClick, enabled = skipped)
        Text(
            text = stringResource(R.string.settings_show_skipped_note),
            color = WartuiTheme.colors.hint,
            style = WartuiTheme.type.small,
        )
    }
}

@Composable
private fun DeviceBox(
    state: SettingsUiState,
    actions: SettingsActions,
) {
    val title = state.deviceTitle?.text ?: stringResource(R.string.settings_device_title)
    TitledBox(title = title, modifier = Modifier.fillMaxWidth()) {
        state.deviceRows.forEach { ModelRow(it, actions) }
        state.sd?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
        if (state.canFormatSd) {
            BlockButton(
                text = stringResource(R.string.settings_format_sd),
                onClick = actions.onFormatSd,
                modifier = Modifier.padding(top = 8.dp),
                destructive = true,
            )
        }
    }
}

/** A row of the model's, drawn as its kind says. A lock, or a note, shows under it. */
@Composable
private fun ModelRow(
    card: RowCard,
    actions: SettingsActions,
) {
    val label = stringResource(card.row.label())
    when (val kind = card.kind) {
        RowKind.Stepper -> {
            StepperRow(
                label = label,
                value = card.value.text,
                onDecrease = { actions.onNudge(card.row, -1) },
                onIncrease = { actions.onNudge(card.row, 1) },
                lockReason = card.lock?.text,
                canDecrease = card.canStepDown,
                canIncrease = card.canStepUp,
                note = card.note?.text,
            )
        }

        is RowKind.Switch -> {
            Column {
                SwitchRow(
                    label = label,
                    on = kind.on,
                    onToggle = { actions.onToggle(card.row) },
                    lockReason = card.lock?.text,
                )
                card.note?.let { Text(text = it.text, color = WartuiTheme.colors.hint, style = WartuiTheme.type.small) }
            }
        }
    }
}

/** The units, each a box that flips to the other unit on a tap. */
@Composable
private fun UnitsRow(
    units: Units,
    enabled: Boolean,
    onDistance: (Distance) -> Unit,
    onTemperature: (Temperature) -> Unit,
) {
    val colors = WartuiTheme.colors
    Row(
        modifier = Modifier.fillMaxWidth().heightIn(min = 48.dp),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Text(
            text = stringResource(R.string.settings_units),
            modifier = Modifier.weight(1f),
            color = if (enabled) colors.text else colors.dim,
            style = WartuiTheme.type.body,
        )
        val distance =
            when (units.distance) {
                Distance.METERS -> R.string.units_meters
                Distance.FEET -> R.string.units_feet
            }
        UnitBox(stringResource(distance), enabled) {
            onDistance(
                when (units.distance) {
                    Distance.METERS -> Distance.FEET
                    Distance.FEET -> Distance.METERS
                },
            )
        }
        val temperature =
            when (units.temperature) {
                Temperature.CELSIUS -> R.string.units_celsius
                Temperature.FAHRENHEIT -> R.string.units_fahrenheit
            }
        UnitBox(stringResource(temperature), enabled) {
            onTemperature(
                when (units.temperature) {
                    Temperature.CELSIUS -> Temperature.FAHRENHEIT
                    Temperature.FAHRENHEIT -> Temperature.CELSIUS
                },
            )
        }
    }
}

@Composable
private fun UnitBox(
    text: String,
    enabled: Boolean,
    onClick: () -> Unit,
) {
    val ink = if (enabled) WartuiTheme.colors.text else WartuiTheme.colors.dim
    Box(
        modifier =
            Modifier
                .widthIn(min = 56.dp)
                .heightIn(min = 48.dp)
                .border(WartuiTheme.rule, ink, WartuiTheme.shape)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        contentAlignment = Alignment.Center,
    ) {
        Text(text = text, color = ink, style = WartuiTheme.type.body, textAlign = TextAlign.Center)
    }
}

/** A row that opens a page. */
@Composable
private fun PageRow(
    text: String,
    onClick: () -> Unit,
) {
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(role = Role.Button, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text = text, modifier = Modifier.weight(1f), color = WartuiTheme.colors.text, style = WartuiTheme.type.body)
        Text(
            text = stringResource(R.string.settings_open_page),
            modifier = Modifier.clearAndSetSemantics {},
            color = WartuiTheme.colors.text,
            style = WartuiTheme.type.body,
        )
    }
}

/** The app's version and commit, whose the brand is, and the licenses. */
@Composable
private fun AboutBox(onOpenLicenses: () -> Unit) {
    TitledBox(title = stringResource(R.string.about_title), modifier = Modifier.fillMaxWidth()) {
        Column(verticalArrangement = Arrangement.spacedBy(8.dp)) {
            Text(
                text = stringResource(R.string.about_version, BuildConfig.VERSION_NAME, BuildConfig.GIT_COMMIT),
                color = WartuiTheme.colors.text,
                style = WartuiTheme.type.body,
            )
            Wordmark(Mark.DeadBearRacing)
            Text(
                text = stringResource(R.string.about_ownership),
                color = WartuiTheme.colors.hint,
                style = WartuiTheme.type.small,
            )
            BlockButton(text = stringResource(R.string.about_licenses), onClick = onOpenLicenses)
        }
    }
}

/**
 * A destructive yes and no, the format's and a key's clear. A preview has no window for a sheet, so
 * it draws the sheet's body where [modifier] places it, along the bottom, and above the keyboard
 * the preview renderer draws over a page with a text field.
 */
@Composable
internal fun DestructiveConfirm(
    line: String,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
) {
    if (LocalInspectionMode.current) {
        ConfirmSheetContent(
            line = line,
            yes = stringResource(R.string.confirm_yes),
            no = stringResource(R.string.confirm_no),
            destructive = true,
            onYes = onYes,
            onNo = onNo,
            modifier = modifier.imePadding(),
        )
    } else {
        ConfirmSheet(line = line, onYes = onYes, onNo = onNo, destructive = true)
    }
}

/** A page behind the tab: its title over its body, and BACK. The system back gesture leaves it too. */
@Composable
internal fun SettingsPage(
    title: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(
        modifier =
            modifier
                .fillMaxSize()
                .verticalScroll(rememberScrollState())
                .padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TitledBox(title = title, modifier = Modifier.fillMaxWidth()) {
            Column(verticalArrangement = Arrangement.spacedBy(8.dp), content = content)
        }
        BlockButton(text = stringResource(R.string.settings_back), onClick = onBack)
    }
}

// Previews: from sample states. The text is sample data, not the app's wording, and every SSID is
// invented.

internal fun previewLine(
    text: String,
    tone: CoreTone = CoreTone.TEXT,
) = TextLine(text, tone)

private fun sampleRow(
    row: SettingsRow,
    value: String,
    kind: RowKind = RowKind.Stepper,
    group: SettingsGroup = SettingsGroup.BRIDGE,
    lock: String? = null,
    canStepDown: Boolean = true,
    canStepUp: Boolean = true,
    note: String? = null,
) = RowCard(
    row = row,
    group = group,
    kind = kind,
    value = previewLine(value),
    lock = lock?.let { previewLine(it, CoreTone.HINT) },
    canStepDown = canStepDown,
    canStepUp = canStepUp,
    note = note?.let { previewLine(it, CoreTone.HINT) },
)

private val SamplePhoneRows =
    listOf(
        sampleRow(SettingsRow.WAIT_FOR_FIX, "on", RowKind.Switch(true), SettingsGroup.PHONE),
        sampleRow(SettingsRow.REMEMBER_BRIDGE, "on", RowKind.Switch(true), SettingsGroup.PHONE),
    )

private val SampleDeviceRows =
    listOf(
        sampleRow(SettingsRow.POOL, "US"),
        sampleRow(SettingsRow.PLANNER, "weighted"),
        sampleRow(SettingsRow.SPARSE_NODES, "auto"),
        sampleRow(SettingsRow.FAN, "40%"),
        sampleRow(SettingsRow.WARDRIVE_ESP, "on", RowKind.Switch(true), note = "open to any phone in range"),
        sampleRow(SettingsRow.SD_LOG, "on", RowKind.Switch(true)),
        sampleRow(SettingsRow.SD_SPEED, "fast", canStepUp = false),
        sampleRow(SettingsRow.GPS_RATE, "5 Hz"),
    )

/** Every device row as the model shows it with no device: locked, with no value. */
private val SampleOfflineRows =
    SampleDeviceRows
        .filter { it.row != SettingsRow.GPS_RATE }
        .map { card ->
            val kind = if (card.kind is RowKind.Switch) RowKind.Switch(false) else RowKind.Stepper
            sampleRow(card.row, "", kind, lock = "no device", canStepDown = false, canStepUp = false)
        }

internal val SampleSettings =
    SettingsUiState(
        phoneRows = SamplePhoneRows,
        deviceRows = SampleDeviceRows,
        deviceTitle = previewLine("device 44:C0"),
        prefs = PhonePrefsState(),
        keys = KeysShown(wdgwars = "abc••••••456", wigleName = null, wigleToken = null),
        clearConfirm = null,
        excluded = listOf("Example Home", "Example Office", "Example Hotspot"),
        excludedRefusal = null,
        dirty = true,
        sd = previewLine("SD 29.7 GB, 29.6 GB free"),
        canFormatSd = true,
        formatConfirm = null,
        map = MapPageState(),
        territory = sampleTerritory(TerritoryState.OFF),
        streets = sampleStreets(),
        skippedMessages = true,
    )

internal val NoSettingsActions =
    SettingsActions(
        onNudge = { _, _ -> },
        onToggle = {},
        onKeepScreenOn = {},
        onVibrate = {},
        onPhoneWifi = {},
        onOpenThrottleScreen = {},
        onCloseThrottleSheet = {},
        onDistance = {},
        onTemperature = {},
        onOpenMap = {},
        onOpenKeys = {},
        onOpenExcluded = {},
        onOpenLicenses = {},
        onFormatSd = {},
        onConfirmFormat = {},
        onCancelFormat = {},
        onApply = {},
        onDiscard = {},
        onShowSkippedMessages = {},
    )

@Composable
private fun SettingsPreview(state: SettingsUiState) {
    PreviewFrame { SettingsScreen(state = state, actions = NoSettingsActions) }
}

// The whole tab, in one image each: taller than a phone, which scrolls.
@Preview(widthDp = 411, heightDp = 1560)
@Composable
private fun SettingsConnectedDirtyPreview() {
    SettingsPreview(SampleSettings)
}

@Preview(widthDp = 411, heightDp = 1560)
@Composable
private fun SettingsNoDevicePreview() {
    SettingsPreview(
        SampleSettings.copy(
            deviceRows = SampleOfflineRows,
            deviceTitle = null,
            dirty = false,
            sd = null,
            canFormatSd = false,
            prefs = PhonePrefsState(keepScreenOn = false, units = Units(Distance.FEET, Temperature.FAHRENHEIT)),
            skippedMessages = false,
        ),
    )
}

// The phone box alone, with phone Wi-Fi on while Android throttles its scans.
@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsPhoneWifiThrottledPreview() {
    SettingsPreview(SampleSettings.copy(prefs = PhonePrefsState(phoneWifi = true), throttleNote = true))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsFormatConfirmPreview() {
    SettingsPreview(SampleSettings.copy(formatConfirm = previewLine("everything on the 29.7 GB card is erased")))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsAboutPreview() {
    PreviewFrame { AboutBox(onOpenLicenses = {}) }
}
