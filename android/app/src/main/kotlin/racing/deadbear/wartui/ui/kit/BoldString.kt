package racing.deadbear.wartui.ui.kit

import android.graphics.Typeface
import android.text.Spanned
import android.text.style.StyleSpan
import androidx.annotation.StringRes
import androidx.compose.runtime.Composable
import androidx.compose.runtime.remember
import androidx.compose.ui.platform.LocalResources
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.SpanStyle
import androidx.compose.ui.text.buildAnnotatedString
import androidx.compose.ui.text.font.FontWeight

/** The string resource [id] with its `<b>` words in bold, which `stringResource` drops. */
@Composable
fun boldStringResource(
    @StringRes id: Int,
): AnnotatedString {
    val text = LocalResources.current.getText(id)
    return remember(text) { bold(text) }
}

private fun bold(text: CharSequence): AnnotatedString =
    buildAnnotatedString {
        append(text.toString())
        if (text !is Spanned) return@buildAnnotatedString
        text
            .getSpans(0, text.length, StyleSpan::class.java)
            .filter { it.style == Typeface.BOLD }
            .forEach { addStyle(SpanStyle(fontWeight = FontWeight.Bold), text.getSpanStart(it), text.getSpanEnd(it)) }
    }
