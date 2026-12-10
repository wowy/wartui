package racing.deadbear.wartui.ui.shell

import androidx.activity.compose.LocalActivity
import androidx.compose.foundation.background
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.navigationBarsPadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.statusBarsPadding
import androidx.compose.material3.Scaffold
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.getValue
import androidx.compose.ui.Modifier
import androidx.compose.ui.unit.dp
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.compose.LifecycleEventEffect
import androidx.lifecycle.compose.collectAsStateWithLifecycle
import androidx.navigation.NavHostController
import androidx.navigation.compose.NavHost
import androidx.navigation.compose.composable
import androidx.navigation.compose.currentBackStackEntryAsState
import androidx.navigation.compose.rememberNavController
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.StatusLine
import racing.deadbear.wartui.ui.device.DeviceActions
import racing.deadbear.wartui.ui.device.DeviceScreen
import racing.deadbear.wartui.ui.device.DeviceViewModel
import racing.deadbear.wartui.ui.kit.Mark
import racing.deadbear.wartui.ui.kit.Tab
import racing.deadbear.wartui.ui.kit.TabBar
import racing.deadbear.wartui.ui.kit.Wordmark
import racing.deadbear.wartui.ui.scan.ScanScreen
import racing.deadbear.wartui.ui.scan.ScanViewModel
import racing.deadbear.wartui.ui.theme.WartuiTheme

/**
 * The app's frame on every tab: the wordmark and the link's line on top, the core's notice under
 * them while it holds one, the tabs along the bottom, and the selected tab between. No tab draws
 * a notice of its own.
 */
@Composable
fun Shell(
    shell: ShellViewModel,
    scan: ScanViewModel,
    device: DeviceViewModel,
    modifier: Modifier = Modifier,
) {
    val header by shell.uiState.collectAsStateWithLifecycle()
    val requested by shell.requested.collectAsStateWithLifecycle()
    val navController = rememberNavController()
    val start = shell.startTab
    val entry by navController.currentBackStackEntryAsState()
    val selected = entry?.destination?.route?.let { route -> Tab.entries.firstOrNull { it.name == route } } ?: start
    val open = { tab: Tab ->
        navController.open(tab, start)
        shell.opened(tab)
    }
    val colors = WartuiTheme.colors
    Scaffold(
        modifier = modifier,
        topBar = { Header(header) },
        bottomBar = {
            TabBar(
                selected = selected,
                onSelect = open,
                modifier = Modifier.background(colors.raised).navigationBarsPadding(),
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
            composable(Tab.Device.name) { DeviceRoute(device) }
            composable(Tab.Scan.name) { ScanRoute(scan, onOpenDevice = { open(Tab.Device) }) }
            composable(Tab.Map.name) { Placeholder(R.string.tab_map) }
            composable(Tab.Captures.name) { Placeholder(R.string.tab_captures) }
            composable(Tab.Settings.name) { Placeholder(R.string.tab_settings) }
        }
        // After the NavHost, which sets the graph a navigation needs.
        LaunchedEffect(requested) {
            requested?.let { tab ->
                navController.open(tab, start)
                shell.shown()
            }
        }
    }
}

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
        // Both lines carry failures the operator needs to read whole, so they wrap.
        StatusLine(state.link, maxLines = Int.MAX_VALUE)
        state.notice?.let { StatusLine(it, maxLines = Int.MAX_VALUE) }
    }
}

@Composable
private fun ScanRoute(
    scan: ScanViewModel,
    onOpenDevice: () -> Unit,
) {
    val state by scan.uiState.collectAsStateWithLifecycle()
    ScanScreen(
        state = state,
        onStartWifi = scan::startWifi,
        onStartWifiBt = scan::startWifiBt,
        onStartWithoutFix = scan::startWithoutFix,
        onRemedy = scan::remedy,
        onStop = scan::stop,
        onConfirmStop = scan::confirmStop,
        onCancelStop = scan::cancelStop,
        onDone = scan::done,
        onOpenDevice = onOpenDevice,
    )
}

/** The sky is shown only while on screen: leaving the tab or the app closes it. */
@Composable
private fun DeviceRoute(device: DeviceViewModel) {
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
                onSimulate = device::simulate,
                onCancel = device::cancel,
                onOpenPairing = device::openPairing,
                onPickTile = device::pickTile,
                onPowerCycle = device::powerCycle,
                onConfirmPowerCycle = device::confirmPowerCycle,
                onShowSky = device::showSky,
                onDisconnect = device::disconnect,
                onConfirmDisconnect = device::confirmDisconnect,
                onCancelConfirm = device::cancelConfirm,
            ),
    )
}
