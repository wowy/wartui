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
import racing.deadbear.wartui.ui.kit.SwitchRow
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.kit.Tone
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.theme.WartuiTheme
import racing.deadbear.wartui.core.Tone as CoreTone

/** What the Settings tab's taps call, each the ViewModel's action, or a page to open. */
data class SettingsActions(
    val onToggle: (SettingsRow) -> Unit,
    val onKeepScreenOn: (Boolean) -> Unit,
    val onVibrate: (Boolean) -> Unit,
    val onPhoneWifi: (Boolean) -> Unit,
    val onPhoneBluetooth: (Boolean) -> Unit,
    val onPhoneCell: (Boolean) -> Unit,
    val onOpenThrottleScreen: () -> Unit,
    val onCloseThrottleSheet: () -> Unit,
    val onDistance: (Distance) -> Unit,
    val onTemperature: (Temperature) -> Unit,
    val onOpenMap: () -> Unit,
    val onOpenKeys: () -> Unit,
    val onOpenExcluded: () -> Unit,
    val onOpenLicenses: () -> Unit,
    val onOpenDeviceSettings: () -> Unit,
    val onShowSkippedMessages: () -> Unit,
)

/**
 * The Settings tab, drawn from [state]: the phone's settings, the way to the device's, and About.
 * Every row here takes effect at once, so the tab has no APPLY. The device's rows are staged on the
 * device settings page, behind the gear on the Device tab's card, where the device they set is
 * shown. Above them is a line for each stored setting that could not be read. It holds no state:
 * the Wi-Fi scan throttling sheet is up while [state] says so.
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
            state.faults.forEach { StatusLine(it, maxLines = Int.MAX_VALUE) }
            PhoneBox(state, actions)
            DeviceBox(state, actions.onOpenDeviceSettings)
            AboutBox(actions.onOpenLicenses)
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
        // A phone row is a switch: the model gives the phone no stepper to nudge.
        state.phoneRows.forEach { ModelRow(it, onNudge = { _, _ -> }, onToggle = actions.onToggle) }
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
        PhoneSourceRow(
            label = stringResource(R.string.settings_phone_wifi),
            hint = stringResource(R.string.settings_phone_wifi_hint),
            on = shown.phoneWifi,
            loaded = loaded,
            onToggle = actions.onPhoneWifi,
            note = stringResource(R.string.settings_phone_wifi_throttled).takeIf { state.throttleNote },
        )
        PhoneSourceRow(
            label = stringResource(R.string.settings_phone_bluetooth),
            hint = stringResource(R.string.settings_phone_bluetooth_hint),
            on = shown.phoneBluetooth,
            loaded = loaded,
            onToggle = actions.onPhoneBluetooth,
        )
        if (state.cellRadio) {
            PhoneSourceRow(
                label = stringResource(R.string.settings_phone_cell),
                hint = stringResource(R.string.settings_phone_cell_hint),
                on = shown.phoneCell,
                loaded = loaded,
                onToggle = actions.onPhoneCell,
            )
        }
        UnitsRow(shown.units, loaded, actions.onDistance, actions.onTemperature)
        PageRow(stringResource(R.string.settings_map), actions.onOpenMap)
        PageRow(stringResource(R.string.settings_api_keys), actions.onOpenKeys)
        // A list that cannot be read has no count: 0 would say that nothing was excluded.
        val excluded =
            if (state.excludedLock == null) {
                stringResource(R.string.settings_excluded, state.excluded.size)
            } else {
                stringResource(R.string.excluded_title)
            }
        PageRow(excluded, actions.onOpenExcluded)
        SkippedMessagesButton(state.skippedMessages, actions.onShowSkippedMessages)
    }
}

/**
 * One of the phone's own radios as a capture's source: the switch, what it does ([hint]), and the
 * [note] while something holds its scans back.
 */
@Composable
private fun PhoneSourceRow(
    label: String,
    hint: String,
    on: Boolean,
    loaded: Boolean,
    onToggle: (Boolean) -> Unit,
    note: String? = null,
) {
    Column(modifier = Modifier.padding(bottom = 4.dp), verticalArrangement = Arrangement.spacedBy(4.dp)) {
        SwitchRow(label = label, on = on, onToggle = onToggle, enabled = loaded)
        Text(
            text = hint,
            color = WartuiTheme.colors.hint,
            style = WartuiTheme.type.small,
        )
        if (note != null) StatusLine(text = note, tone = Tone.Warning, maxLines = Int.MAX_VALUE)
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

/**
 * The way to the device settings page, where the device's rows are. With no device linked there is
 * nothing to set, so the row is dim, takes no tap, and says why.
 */
@Composable
private fun DeviceBox(
    state: SettingsUiState,
    onOpen: () -> Unit,
) {
    val title = state.deviceTitle?.text ?: stringResource(R.string.settings_device_title)
    TitledBox(title = title, modifier = Modifier.fillMaxWidth()) {
        PageRow(stringResource(R.string.settings_device_settings), onOpen, enabled = state.deviceSettingsOpen)
        if (!state.deviceSettingsOpen) {
            Text(
                text = stringResource(R.string.settings_device_none),
                color = WartuiTheme.colors.hint,
                style = WartuiTheme.type.small,
            )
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

/** A row that opens a page. While not [enabled] it is dim and takes no tap. */
@Composable
private fun PageRow(
    text: String,
    onClick: () -> Unit,
    enabled: Boolean = true,
) {
    val ink = if (enabled) WartuiTheme.colors.text else WartuiTheme.colors.dim
    Row(
        modifier =
            Modifier
                .fillMaxWidth()
                .heightIn(min = 48.dp)
                .clickable(enabled = enabled, role = Role.Button, onClick = onClick),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Text(text = text, modifier = Modifier.weight(1f), color = ink, style = WartuiTheme.type.body)
        Text(
            text = stringResource(R.string.settings_open_page),
            modifier = Modifier.clearAndSetSemantics {},
            color = ink,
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
 * A destructive yes and no, the format's, a key's clear and a kept area's removal, with [detail]
 * under the line for what the yes takes. A preview has no window for a sheet, so it draws the
 * sheet's body where [modifier] places it, along the bottom, and above the keyboard the preview
 * renderer draws over a page with a text field.
 */
@Composable
internal fun DestructiveConfirm(
    line: String,
    onYes: () -> Unit,
    onNo: () -> Unit,
    modifier: Modifier = Modifier,
    detail: @Composable ColumnScope.() -> Unit = {},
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
            detail = detail,
        )
    } else {
        ConfirmSheet(line = line, onYes = onYes, onNo = onNo, destructive = true, detail = detail)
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

/** A row as the model gives it, for a preview: the device settings page's samples use it too. */
internal fun sampleRow(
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

internal val SampleSettings =
    SettingsUiState(
        phoneRows = SamplePhoneRows,
        deviceTitle = previewLine("device 44:C0"),
        prefs = PhonePrefsState(),
        keys = KeysShown(wdgwars = "abc••••••456", wigleName = null, wigleToken = null),
        clearConfirm = null,
        faults = emptyList(),
        excluded = listOf("Example Home", "Example Office", "Example Hotspot"),
        excludedRefusal = null,
        excludedLock = null,
        newExcludedConfirm = null,
        map = MapPageState(),
        territory = sampleTerritory(TerritoryState.OFF),
        streets = sampleStreets(),
        skippedMessages = true,
        cellRadio = true,
    )

internal val NoSettingsActions =
    SettingsActions(
        onToggle = {},
        onKeepScreenOn = {},
        onVibrate = {},
        onPhoneWifi = {},
        onPhoneBluetooth = {},
        onPhoneCell = {},
        onOpenThrottleScreen = {},
        onCloseThrottleSheet = {},
        onDistance = {},
        onTemperature = {},
        onOpenMap = {},
        onOpenKeys = {},
        onOpenExcluded = {},
        onOpenLicenses = {},
        onOpenDeviceSettings = {},
        onShowSkippedMessages = {},
    )

@Composable
private fun SettingsPreview(state: SettingsUiState) {
    PreviewFrame { SettingsScreen(state = state, actions = NoSettingsActions) }
}

// The whole tab, in one image each: taller than a phone, which scrolls.
@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun SettingsConnectedPreview() {
    SettingsPreview(SampleSettings)
}

/** At 320 dp, the narrowest phone the app supports. */
@Preview(widthDp = 320, heightDp = 1600)
@Composable
private fun SettingsConnectedNarrowPreview() {
    SettingsPreview(SampleSettings)
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun SettingsNoDevicePreview() {
    SettingsPreview(
        SampleSettings.copy(
            deviceTitle = null,
            prefs = PhonePrefsState(keepScreenOn = false, units = Units(Distance.FEET, Temperature.FAHRENHEIT)),
            skippedMessages = false,
        ),
    )
}

// The phone box alone, with every one of the phone's radios on while Android throttles its Wi-Fi scans.
@Preview(widthDp = 411, heightDp = 1100)
@Composable
private fun SettingsPhoneRadiosPreview() {
    SettingsPreview(
        SampleSettings.copy(prefs = PhonePrefsState(phoneWifi = true, phoneBluetooth = true), throttleNote = true),
    )
}

/** The saved excluded list and a key that could not be read. */
@Preview(widthDp = 411, heightDp = 1500)
@Composable
private fun SettingsFaultsPreview() {
    SettingsPreview(
        SampleSettings.copy(
            faults =
                listOf(
                    previewLine("excluded ssids could not be read: start a new list to scan again", CoreTone.WARNING),
                    previewLine("WDGWars key could not be read: set it again", CoreTone.WARNING),
                ),
            excluded = emptyList(),
            excludedLock = SampleExcludedLock,
        ),
    )
}

@Preview(widthDp = 411, heightDp = 1400)
@Composable
private fun SettingsNoCellRadioPreview() {
    SettingsPreview(SampleSettings.copy(cellRadio = false))
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun SettingsAboutPreview() {
    PreviewFrame { AboutBox(onOpenLicenses = {}) }
}
