package racing.deadbear.wartui.ui.settings

import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The open-source licenses, `res/raw/licenses.txt` as [text], in mono, scrolling. */
@Composable
fun LicensesPage(
    text: String,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    SettingsPage(title = stringResource(R.string.licenses_title), onBack = onBack, modifier = modifier) {
        Text(text = text, color = WartuiTheme.colors.text, style = WartuiTheme.type.small)
    }
}

/** `res/raw/licenses.txt`, read off the main thread: empty until it has been read. */
@Composable
fun rememberLicenses(): String {
    val resources = LocalContext.current.resources
    val text by produceState("", resources) {
        value = withContext(Dispatchers.IO) { resources.openRawResource(R.raw.licenses).bufferedReader().use { it.readText() } }
    }
    return text
}

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun LicensesPreview() {
    // A preview runs no effect, so it reads the file in place.
    val text =
        LocalContext.current.resources
            .openRawResource(R.raw.licenses)
            .bufferedReader()
            .use { it.readText() }
    PreviewFrame { LicensesPage(text = text, onBack = {}) }
}
