package racing.deadbear.wartui.ui.shell

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.runtime.retain.RetainedEffect
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.lifecycle.compose.dropUnlessResumed
import androidx.navigation.NavController
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.captures.CapturesActions
import racing.deadbear.wartui.ui.captures.CapturesScreen
import racing.deadbear.wartui.ui.captures.CapturesViewModel
import racing.deadbear.wartui.ui.captures.UploadActions
import racing.deadbear.wartui.ui.device.DeviceActions
import racing.deadbear.wartui.ui.device.DeviceScreen
import racing.deadbear.wartui.ui.device.DeviceSettingsActions
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.device.SettingsOrigin
import racing.deadbear.wartui.ui.kit.Mark
import racing.deadbear.wartui.ui.kit.Tab
import racing.deadbear.wartui.ui.kit.TabBar
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.kit.boldStringResource
import racing.deadbear.wartui.ui.map.MapActions
import racing.deadbear.wartui.ui.map.MapScreen
import racing.deadbear.wartui.ui.map.MapViewModel
import racing.deadbear.wartui.ui.scan.ScanScreen
import racing.deadbear.wartui.ui.scan.ScanUiState
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.settings.ApiKeysPage
import racing.deadbear.wartui.ui.settings.ExcludedActions
import racing.deadbear.wartui.ui.settings.ExcludedPage
import racing.deadbear.wartui.ui.settings.KeysActions
import racing.deadbear.wartui.ui.settings.LicensesPage
import racing.deadbear.wartui.ui.settings.MapPage
import racing.deadbear.wartui.ui.settings.MapPageActions
import racing.deadbear.wartui.ui.settings.SettingsActions
import racing.deadbear.wartui.ui.settings.SettingsScreen
import racing.deadbear.wartui.ui.settings.SettingsViewModel
import racing.deadbear.wartui.ui.settings.rememberLicenses
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The app's frame on every tab: the wordmark and the link's line on top, the tabs along the
 * bottom, and the selected tab between. The core's notice is a banner drawn over the top of the
 * screen while it holds one, so it never moves the layout. No tab draws a notice of its own.
 * The messages saying why location, notifications and Bluetooth are asked are sheets drawn here
 * too, one at a time, since Start, the Map tab, REFRESH, UPDATE and the Device tab's FIND DEVICES
 * ask from different tabs.
 */
@Composable
fun Shell(
    shell: ShellViewModel,
    scan: ScanViewModel,
    device: DeviceViewModel,
    map: MapViewModel,
    settings: SettingsViewModel,
    captures: CapturesViewModel,
    modifier: Modifier = Modifier,
) {
    val header by shell.uiState.collectAsStateWithLifecycle()
    val requested by shell.requested.collectAsStateWithLifecycle()
    val navController = rememberNavController()
    val start = shell.startTab
    val entry by navController.currentBackStackEntryAsState()
    val selected = entry?.destination?.route?.let(::tabOf) ?: start
    // From the navigation itself, whatever opened the tab. `selected` reads as the start tab until a
    // recreated activity's stack is back, and a lifecycle would count the background as leaving.
    DisposableEffect(navController, device) {
        val listener =
            NavController.OnDestinationChangedListener { _, destination, _ ->
                device.tabSelected(destination.route?.let(::tabOf) == Tab.Device)
            }
        navController.addOnDestinationChangedListener(listener)
        onDispose { navController.removeOnDestinationChangedListener(listener) }
    }
    val open = { tab: Tab ->
        navController.open(tab, start)
        shell.opened(tab)
    }
    // A tap on the tab already shown goes to its root: `open` restores the tab's stack as saved,
    // a page above the root included. On the Map tab it also puts the camera back.
    // A tap on the Map tab from another one shows the live map, sent before the tab opens so the
    // core never reads the capture it leaves. Only a tap does: `open` and a requested tab keep the
    // capture shown, so the one MAP picks on the Captures tab holds.
    val select = { tab: Tab ->
        if (tab == selected) {
            navController.popBackStack(tab.name, inclusive = false)
            shell.opened(tab)
            if (tab == Tab.Map) map.reset()
        } else {
            if (tab == Tab.Map) map.showDefault()
            open(tab)
        }
    }
    val colors = WartuiTheme.colors
    Box(modifier = modifier) {
        Scaffold(
            modifier = Modifier.fillMaxSize(),
            topBar = { Header(header) },
            bottomBar = {
                TabBar(
                    selected = selected,
                    onSelect = select,
                    modifier = Modifier.background(colors.raised).navigationBarsPadding(),
                    marked = if (header.deviceSettingsDirty) setOf(Tab.Device) else emptySet(),
                )
            },
            containerColor = colors.ground,
            contentColor = colors.text,
        ) { padding ->
            NavHost(
                navController = navController,
                startDestination = start.name,
                modifier = Modifier.padding(padding),
            ) {
                composable(Tab.Device.name) { DeviceRoute(device, onReturnToSettings = { open(Tab.Settings) }) }
                composable(Tab.Scan.name) {
                    ScanRoute(
                        scan,
                        onOpenDevice = { open(Tab.Device) },
                        // The Captures tab prepares it and asks: nothing is sent to a site from here.
                        onUpload = { capture -> if (captures.upload(capture)) open(Tab.Captures) },
                    )
                }
                composable(Tab.Map.name) {
                    MapRoute(
                        map,
                        // Onto the Settings tab's root, so BACK from the keys page lands on the tab.
                        onOpenKeys =
                            dropUnlessResumed {
                                open(Tab.Settings)
                                navController.navigate(SETTINGS_KEYS) {
                                    popUpTo(Tab.Settings.name)
                                    launchSingleTop = true
                                }
                            },
                    )
                }
                composable(Tab.Captures.name) {
                    CapturesRoute(
                        captures,
                        onOpenMap = { open(Tab.Map) },
                        onOpenScan = { open(Tab.Scan) },
                        onOpenSettings = { open(Tab.Settings) },
                    )
                }
                // A page's open and BACK act once, so a double tap never opens two or leaves the tab.
                composable(Tab.Settings.name) {
                    SettingsRoute(
                        settings,
                        // The page is the Device tab's own state: open it, then show the tab.
                        // Leaving the page comes back here.
                        onOpenDeviceSettings =
                            dropUnlessResumed {
                                device.openSettings(SettingsOrigin.SettingsTab)
                                open(Tab.Device)
                            },
                        pages =
                            SettingsPages(
                                map = dropUnlessResumed { navController.navigate(SETTINGS_MAP) },
                                keys = dropUnlessResumed { navController.navigate(SETTINGS_KEYS) },
                                excluded = dropUnlessResumed { navController.navigate(SETTINGS_EXCLUDED) },
                                licenses = dropUnlessResumed { navController.navigate(SETTINGS_LICENSES) },
                            ),
                    )
                }
                composable(SETTINGS_MAP) {
                    MapPageRoute(
                        settings,
                        onBack = dropUnlessResumed { navController.popBackStack() },
                        onOpenKeys = dropUnlessResumed { navController.navigate(SETTINGS_KEYS) },
                    )
                }
                composable(SETTINGS_KEYS) { KeysRoute(settings, onBack = dropUnlessResumed { navController.popBackStack() }) }
                composable(SETTINGS_EXCLUDED) {
                    ExcludedRoute(settings, onBack = dropUnlessResumed { navController.popBackStack() })
                }
                composable(SETTINGS_LICENSES) {
                    LicensesPage(licenses = rememberLicenses(), onBack = dropUnlessResumed { navController.popBackStack() })
                }
            }
            // After the NavHost, which sets the graph a navigation needs.
            LaunchedEffect(requested) {
                requested?.let { tab ->
                    // Opening the tab already shown would replace its entry, stopping and starting
                    // its screen: the Map tab's view would stop mid-move and leave the camera there.
                    if (navController.currentDestination?.route != tab.name) navController.open(tab, start)
                    shell.shown()
                }
            }
        }
        NoticeBanner(
            notice = header.notice,
            onDismiss = shell::dismissNotice,
            modifier =
                Modifier
                    .align(Alignment.TopCenter)
                    .statusBarsPadding()
                    .padding(horizontal = 16.dp, vertical = 8.dp),
        )
        if (header.explainingLocation) {
            PermissionWhySheet(
                line = boldStringResource(R.string.location_why),
                onContinue = shell::continueLocation,
                onNoThanks = shell::noThanksLocation,
                onDismiss = shell::dismissLocation,
            )
        } else if (header.explainingNotifications) {
            PermissionWhySheet(
                line = stringResource(R.string.notifications_why),
                onContinue = shell::continueNotifications,
                onNoThanks = shell::noThanksNotifications,
                onDismiss = shell::dismissNotifications,
            )
        } else if (header.explainingBluetooth) {
            PermissionWhySheet(
                line = stringResource(R.string.bluetooth_why),
                onContinue = shell::continueBluetooth,
                onNoThanks = shell::noThanksBluetooth,
                onDismiss = shell::dismissBluetooth,
            )
        }
    }
}

/** The Settings tab's pages, each a route above the tab, which the tab bar shows as Settings. */
private const val SETTINGS_PAGE = "settings/"
private const val SETTINGS_MAP = "${SETTINGS_PAGE}map"
private const val SETTINGS_KEYS = "${SETTINGS_PAGE}keys"
private const val SETTINGS_EXCLUDED = "${SETTINGS_PAGE}excluded"
private const val SETTINGS_LICENSES = "${SETTINGS_PAGE}licenses"

/** The tab [route] belongs to. */
private fun tabOf(route: String): Tab? = if (route.startsWith(SETTINGS_PAGE)) Tab.Settings else Tab.entries.firstOrNull { it.name == route }

/** Each tab keeps its place: leaving one saves its state, and coming back restores it. */
private fun NavHostController.open(
    tab: Tab,
    start: Tab,
) {
    navigate(tab.name) {
        popUpTo(start.name) { saveState = true }
        launchSingleTop = true
        restoreState = true
    }
}

@Composable
private fun Header(state: ShellUiState) {
    Column(
        modifier =
            Modifier
                .fillMaxWidth()
                .background(WartuiTheme.colors.ground)
                .statusBarsPadding()
                .padding(horizontal = 16.dp, vertical = 8.dp),
        verticalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        Wordmark(Mark.Wartui)
        // The link's line carries failures the operator needs to read whole, so it wraps.
        StatusLine(state.link, maxLines = Int.MAX_VALUE)
    }
}

/** UPLOAD acts once, so a double tap asks for one upload. */
@Composable
private fun ScanRoute(
    scan: ScanViewModel,
    onOpenDevice: () -> Unit,
    onUpload: (capture: String) -> Unit,
) {
    val state by scan.uiState.collectAsStateWithLifecycle()
    ScanScreen(
        state = state,
        onStartWifi = scan::startWifi,
        onStartWifiBt = scan::startWifiBt,
        onStartWithoutFix = scan::startWithoutFix,
        onRemedy = scan::remedy,
        onAllowBluetooth = scan::allowBluetooth,
        onStop = scan::stop,
        onConfirmStop = scan::confirmStop,
        onCancelStop = scan::cancelStop,
        onUpload = dropUnlessResumed { (state as? ScanUiState.Summary)?.report?.let { onUpload(it.capture.file) } },
        onDone = scan::done,
        onOpenDevice = onOpenDevice,
    )
}

/**
 * The sky is shown only while on screen: leaving the tab or the app closes it. Leaving the device
 * settings page returns to where it was opened from: [onReturnToSettings] when that was the
 * Settings tab, and the Device tab otherwise, which is already shown.
 */
@Composable
private fun DeviceRoute(
    device: DeviceViewModel,
    onReturnToSettings: () -> Unit,
) {
    val state by device.uiState.collectAsStateWithLifecycle()
    // A rotation stops the activity and disposes this route, but the tab stays on screen, so the
    // sky stays open through one.
    val activity = LocalActivity.current
    val leaving = { activity?.isChangingConfigurations != true }
    DisposableEffect(device) { onDispose { if (leaving()) device.hidden() } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { if (leaving()) device.hidden() }
    DeviceScreen(
        state = state,
        actions =
            DeviceActions(
                onFind = device::find,
                onPick = device::pick,
                onRemedy = device::remedy,
                onConnectUsb = device::connectUsb,
                onSimulate = device::simulate,
                onCancel = device::cancel,
                onOpenSettings = device::openSettings,
                settings =
                    DeviceSettingsActions(
                        onNudge = device::nudge,
                        onToggle = device::toggle,
                        onApply = device::applySettings,
                        onDiscard = device::discardSettings,
                        onFormatSd = device::formatSd,
                        onConfirmFormat = device::confirmFormat,
                        onCancelFormat = device::cancelFormat,
                        onAllowPairing = device::openPairing,
                        onForgetPairings = device::forgetPairings,
                        onBack = { if (device.closeSettings() == SettingsOrigin.SettingsTab) onReturnToSettings() },
                    ),
                onConfirmForgetPairings = device::confirmForgetPairings,
                onPickTile = device::pickTile,
                onPowerCycle = device::powerCycle,
                onConfirmPowerCycle = device::confirmPowerCycle,
                onShowSky = device::showSky,
                onDisconnect = device::disconnect,
                onConfirmDisconnect = device::confirmDisconnect,
                onUpdate = device::update,
                onConfirmUpdate = device::confirmUpdate,
                onStopUpdate = device::stopUpdate,
                onConfirmStopUpdate = device::confirmStopUpdate,
                onDismissUpdate = device::dismissUpdate,
                onCancelConfirm = device::cancelConfirm,
            ),
    )
}

/**
 * Every way into the tab reads the captures again. MAP switches to the Map tab only once the
 * intent went, and OPEN SETTINGS puts the refused upload away first, so it is not waiting on return.
 */
@Composable
private fun CapturesRoute(
    captures: CapturesViewModel,
    onOpenMap: () -> Unit,
    onOpenScan: () -> Unit,
    onOpenSettings: () -> Unit,
) {
    val state by captures.uiState.collectAsStateWithLifecycle()
    LaunchedEffect(captures) { captures.opened() }
    CapturesScreen(
        state = state,
        actions =
            CapturesActions(
                onToggle = captures::toggle,
                onMap = { if (captures.map(it)) onOpenMap() },
                onUpload = captures::upload,
                onShare = captures::askShare,
                onDelete = captures::delete,
                onUploadAllNew = captures::uploadAllNew,
                onDeleteAll = captures::deleteAll,
                onShareWhat = captures::share,
                onCloseAsking = captures::closeAsking,
                onConfirmDelete = captures::confirmDelete,
                onCancelDelete = captures::cancelDelete,
                upload =
                    UploadActions(
                        onConfirm = captures::confirmUpload,
                        onCancel = captures::cancelUpload,
                        onStop = captures::stopUpload,
                        onClose = captures::dismissJob,
                        onOpenSettings = {
                            captures.dismissJob()
                            onOpenSettings()
                        },
                    ),
                onDismissJob = captures::dismissJob,
                onOpenScan = onOpenScan,
            ),
    )
}

/**
 * The core reads the trail only while the map is on screen: it is told when the tab is shown or
 * the app returns, and when the tab is left or the app goes to the background. The layers sheet's
 * API KEYS closes the sheet first, so it is not waiting on return.
 */
@Composable
private fun MapRoute(
    map: MapViewModel,
    onOpenKeys: () -> Unit,
) {
    val state by map.uiState.collectAsStateWithLifecycle()
    // A rotation stops the activity and disposes this route, but the tab stays on screen.
    val activity = LocalActivity.current
    val leaving = { activity?.isChangingConfigurations != true }
    // ON_START also comes as the route enters composition on a started screen.
    LifecycleEventEffect(Lifecycle.Event.ON_START) { map.shown() }
    DisposableEffect(map) { onDispose { if (leaving()) map.hidden() } }
    LifecycleEventEffect(Lifecycle.Event.ON_STOP) { if (leaving()) map.hidden() }
    MapScreen(
        state = state,
        actions =
            MapActions(
                onRecenter = map::recenter,
                onDrag = map::dragged,
                onTap = map::tapped,
                onShowDefault = map::showDefault,
                onStyleLoaded = map::styleLoaded,
                onCameraRest = map::cameraRested,
                onLayers = map::openLayers,
                onCloseLayers = map::closeLayers,
                onTerritories = map::setTerritories,
                onOpenKeys = {
                    map.closeLayers()
                    onOpenKeys()
                },
            ),
    )
}

/** What opens each of the Settings tab's pages. */
private class SettingsPages(
    val map: () -> Unit,
    val keys: () -> Unit,
    val excluded: () -> Unit,
    val licenses: () -> Unit,
)

@Composable
private fun SettingsRoute(
    settings: SettingsViewModel,
    onOpenDeviceSettings: () -> Unit,
    pages: SettingsPages,
) {
    val state by settings.uiState.collectAsStateWithLifecycle()
    // Android's Wi-Fi scan throttle may have changed in Developer options while the app was away.
    LifecycleEventEffect(Lifecycle.Event.ON_RESUME) { settings.onResume() }
    SettingsScreen(
        state = state,
        actions =
            SettingsActions(
                onToggle = settings::toggle,
                onKeepScreenOn = settings::setKeepScreenOn,
                onVibrate = settings::setVibrate,
                onPhoneWifi = settings::setPhoneWifi,
                onPhoneBluetooth = settings::setPhoneBluetooth,
                onPhoneCell = settings::setPhoneCell,
                onOpenThrottleScreen = settings::openThrottleScreen,
                onCloseThrottleSheet = settings::closeThrottleSheet,
                onDistance = { settings.setUnits(it) },
                onTemperature = { settings.setUnits(it) },
                onOpenMap = pages.map,
                onOpenKeys = pages.keys,
                onOpenExcluded = pages.excluded,
                onOpenLicenses = pages.licenses,
                onOpenDeviceSettings = onOpenDeviceSettings,
                onShowSkippedMessages = settings::showSkippedMessages,
            ),
    )
}

@Composable
private fun MapPageRoute(
    settings: SettingsViewModel,
    onBack: () -> Unit,
    onOpenKeys: () -> Unit,
) {
    val state by settings.uiState.collectAsStateWithLifecycle()
    // The saved streets' size is read each time the page opens: a map shown since may have added to it.
    LaunchedEffect(settings) { settings.openedMap() }
    // A confirmation left open goes with the page, so it never greets a later visit. A rotation
    // that brings the page back keeps it up. One while the page fades out does not bring it back,
    // so the effect retires and closes it.
    RetainedEffect(settings) { onRetire { settings.cancelRemove() } }
    MapPage(
        prefs = state.prefs,
        page = state.map,
        territory = state.territory,
        streets = state.streets,
        actions =
            MapPageActions(
                onStreets = settings::setStreets,
                onCache = settings::setMapCache,
                onClear = settings::clearMap,
                onErrors = settings::setMapErrors,
                onTerritories = settings::setTerritories,
                onRefreshAfter = settings::setTerritoryRefresh,
                onCancelFetch = settings::cancelTerritoryFetch,
                onOpenKeys = onOpenKeys,
                onKeepRadius = settings::setKeepRadius,
                onRefreshKept = settings::refreshKept,
                onCancelKeep = settings::cancelKeep,
                onKeepShown = { if (it) settings.keepShown() else settings.keepHidden() },
                onStreetsKeepRadius = settings::setStreetsKeepRadius,
                onRefreshStreets = settings::refreshKeptStreets,
                onCancelStreets = settings::cancelKeepStreets,
                onStreetsKeepShown = { if (it) settings.streetsKeepShown() else settings.streetsKeepHidden() },
                onRemoveArea = settings::askRemove,
                onConfirmRemove = settings::confirmRemove,
                onCancelRemove = settings::cancelRemove,
            ),
        onBack = onBack,
    )
}

@Composable
private fun KeysRoute(
    settings: SettingsViewModel,
    onBack: () -> Unit,
) {
    val state by settings.uiState.collectAsStateWithLifecycle()
    // A confirmation left open goes with the page, so it never greets a later visit. A rotation
    // that brings the page back keeps it up. One while the page fades out does not bring it back,
    // so the effect retires and closes it.
    RetainedEffect(settings) { onRetire { settings.cancelClear() } }
    ApiKeysPage(
        keys = state.keys,
        clearConfirm = state.clearConfirm,
        actions =
            KeysActions(
                onSet = settings::setKey,
                onAskClear = settings::askClear,
                onConfirmClear = settings::confirmClear,
                onCancelClear = settings::cancelClear,
            ),
        onBack = onBack,
    )
}

@Composable
private fun ExcludedRoute(
    settings: SettingsViewModel,
    onBack: () -> Unit,
) {
    val state by settings.uiState.collectAsStateWithLifecycle()
    ExcludedPage(
        excluded = state.excluded,
        refusal = state.excludedRefusal,
        lock = state.excludedLock,
        newConfirm = state.newExcludedConfirm,
        actions =
            ExcludedActions(
                onAdd = settings::addExcluded,
                onRemove = settings::removeExcluded,
                onStartNew = settings::startNewExcluded,
                onConfirmNew = settings::confirmNewExcluded,
                onCancelNew = settings::cancelNewExcluded,
            ),
        onBack = onBack,
    )
}
