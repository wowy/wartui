package racing.deadbear.wartui.ui.settings

import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.itemsIndexed
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.runtime.produceState
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.tooling.preview.Preview
import androidx.compose.ui.unit.dp
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import racing.deadbear.wartui.R
import racing.deadbear.wartui.ui.kit.BlockButton
import racing.deadbear.wartui.ui.kit.PreviewFrame
import racing.deadbear.wartui.ui.kit.TitledBox
import racing.deadbear.wartui.ui.theme.WartuiTheme

/** The Rust crates' notices, an asset the core's AAR carries into the APK. */
private const val RUST_NOTICES = "licenses/rust-crates.txt"

/** The gap between the page's pieces, as [SettingsPage] spaces them. */
private val PieceGap = 12.dp

private const val TITLE = "title"
private const val BLOCK = "block"
private const val BACK = "back"

/**
 * The notices the licenses page lists, each file as its blocks: [app] is `res/raw/licenses.txt`,
 * kept by hand, and [rust] the Rust crates' notices. Both are empty until read.
 */
data class Licenses(
    val app: List<String>,
    val rust: List<String>,
) {
    companion object {
        val None = Licenses(app = emptyList(), rust = emptyList())
    }
}

/**
 * The open-source licenses, in mono: the hand-kept file, then the Rust crates' notices. Together
 * they run to thousands of lines, so the page is a lazy list of their blocks, which measures only
 * those on screen. A lazy list cannot sit inside [SettingsPage]'s scrolling column, so the page
 * lays out the Settings tab's look itself. Blocks stand a blank line apart, as in the files, so
 * the text reads as one document.
 */
@Composable
fun LicensesPage(
    licenses: Licenses,
    onBack: () -> Unit,
    modifier: Modifier = Modifier,
) {
    val lineHeight = WartuiTheme.type.small.lineHeight
    val line = with(LocalDensity.current) { lineHeight.toDp() }
    LazyColumn(modifier = modifier.fillMaxSize(), contentPadding = PaddingValues(16.dp)) {
        item(key = TITLE, contentType = TITLE) {
            TitledBox(title = stringResource(R.string.licenses_title), modifier = Modifier.fillMaxWidth()) {
                licenses.app.firstOrNull()?.let { NoticeBlock(it) }
            }
        }
        // The first block is the title box's, so the list starts at the second.
        items(
            count = (licenses.app.size - 1).coerceAtLeast(0),
            key = { "app-${it + 1}" },
            contentType = { BLOCK },
        ) { i ->
            NoticeBlock(licenses.app[i + 1], Modifier.padding(top = if (i == 0) PieceGap else line))
        }
        // The Rust file opens with its own heading, two blank lines below the hand-kept file.
        itemsIndexed(licenses.rust, key = { i, _ -> "rust-$i" }, contentType = { _, _ -> BLOCK }) { i, block ->
            NoticeBlock(block, Modifier.padding(top = if (i == 0) line * 2 else line))
        }
        // Until the files are read, BACK would sit under the empty title box and then jump
        // thousands of lines down, so a tap meant for the text would leave the page.
        if (licenses.app.isNotEmpty()) {
            item(key = BACK, contentType = BACK) {
                BlockButton(
                    text = stringResource(R.string.settings_back),
                    onClick = onBack,
                    modifier = Modifier.padding(top = PieceGap),
                )
            }
        }
    }
}

@Composable
private fun NoticeBlock(
    text: String,
    modifier: Modifier = Modifier,
) {
    Text(text = text, modifier = modifier, color = WartuiTheme.colors.text, style = WartuiTheme.type.small)
}

/**
 * [text] in the blocks the page lists: the runs of lines between blank or whitespace-only lines,
 * empty ones dropped. A block is a paragraph or an entry's ruled header, small enough to measure
 * at once.
 */
internal fun noticeBlocks(text: String): List<String> =
    buildList {
        val block = mutableListOf<String>()
        for (line in text.lines()) {
            if (line.isNotBlank()) {
                block += line
            } else if (block.isNotEmpty()) {
                add(block.joinToString("\n"))
                block.clear()
            }
        }
        if (block.isNotEmpty()) add(block.joinToString("\n"))
    }

/** Both files, read off the main thread: [Licenses.None] until they have been read. */
@Composable
fun rememberLicenses(): Licenses {
    val context = LocalContext.current
    val resources = context.resources
    val assets = context.assets
    val licenses by produceState(Licenses.None, resources, assets) {
        value =
            withContext(Dispatchers.IO) {
                Licenses(
                    app = noticeBlocks(resources.openRawResource(R.raw.licenses).bufferedReader().use { it.readText() }),
                    rust = noticeBlocks(assets.open(RUST_NOTICES).bufferedReader().use { it.readText() }),
                )
            }
    }
    return licenses
}

// Preview: sample blocks, invented, so it renders without the asset.

private val SampleRule = "=".repeat(72)

private val SampleLicenses =
    Licenses(
        app =
            listOf(
                "Wartui is built on the open-source work below. Each entry names its\nlicense, whose full text follows the entries that share it.",
                "$SampleRule\nAn example library\nExample License 1.0\n$SampleRule",
                "Copyright 2026 The Example Authors\nPermission is granted to use this example as it is.",
            ),
        rust =
            listOf(
                "Rust crates in the Wartui core",
                "The apps run a core written in Rust, built on the crates below.",
                "$SampleRule\nExample License 1.0\nexample-crate 1.2.3, https://example.com/example-crate\n$SampleRule",
                "The example license's text, as its crate packages it.",
            ),
    )

@Preview(widthDp = 411, heightDp = 860)
@Composable
private fun LicensesPreview() {
    PreviewFrame { LicensesPage(licenses = SampleLicenses, onBack = {}) }
}
