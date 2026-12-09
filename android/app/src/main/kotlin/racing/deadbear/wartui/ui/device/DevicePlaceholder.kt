package racing.deadbear.wartui.ui.device

import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.BuildConfig
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.TitledBox

/**
 * The Device tab until its screen arrives. A debug build adds three buttons: one that connects
 * to a real device, the remembered one or the only one nearby, for a bench before the tab's
 * picker exists, and the simulator's two. A release build shows none: the tab's screen brings its
 * own connect, and a simulated capture is test data.
 */
@Composable
fun DevicePlaceholder(
    onConnect: () -> Unit,
    onSimulate: () -> Unit,
    onDisconnect: () -> Unit,
    modifier: Modifier = Modifier,
) {
    Column(
        modifier = modifier.fillMaxSize().padding(16.dp),
        verticalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        TitledBox(title = stringResource(R.string.tab_device), modifier = Modifier.fillMaxWidth()) {}
        if (BuildConfig.DEBUG) {
            BlockButton(text = stringResource(R.string.device_connect), onClick = onConnect)
            BlockButton(text = stringResource(R.string.device_simulate), onClick = onSimulate)
            BlockButton(text = stringResource(R.string.device_disconnect), onClick = onDisconnect)
        }
    }
}
