package racing.deadbear.wartui.ui.shell

import androidx.annotation.StringRes
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.runtime.Composable
import androidx.compose.ui.Modifier
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.unit.dp
import racing.deadbear.wartui.ui.kit.TitledBox

/** A tab whose screen has not arrived: its name in a box. */
@Composable
fun Placeholder(
    @StringRes title: Int,
    modifier: Modifier = Modifier,
) {
    Column(modifier = modifier.fillMaxSize().padding(16.dp)) {
        TitledBox(title = stringResource(title), modifier = Modifier.fillMaxWidth()) {}
    }
}
