package racing.deadbear.wartui.ui.settings

import androidx.annotation.StringRes
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.BrokenRule
import racing.deadbear.wartui.core.SettingsException

/**
 * The settings-refused screen's line for an error: a string resource and what fills it. Kept
 * apart from the screen so a JVM test reaches it.
 */
internal sealed interface RefusalLine {
    /** A line with nothing to fill. */
    data class Plain(
        @StringRes val text: Int,
    ) : RefusalLine

    /** A line filled with where the file fails, `line 4, column 9`. */
    data class At(
        @StringRes val text: Int,
        val detail: String,
    ) : RefusalLine

    /** A line filled with the rule the settings break, which has its own wording. */
    data class Broken(
        @StringRes val text: Int,
        val rule: BrokenRule,
    ) : RefusalLine
}

internal fun refusalLine(error: SettingsException): RefusalLine =
    when (error) {
        is SettingsException.Read -> {
            RefusalLine.Plain(R.string.settings_refused_read)
        }

        is SettingsException.Malformed -> {
            error.detail?.let { RefusalLine.At(R.string.settings_refused_malformed, it) }
                ?: RefusalLine.Plain(R.string.settings_refused_malformed_nowhere)
        }

        is SettingsException.Invalid -> {
            RefusalLine.Broken(R.string.settings_refused_invalid, error.reason)
        }
    }
