package racing.deadbear.wartui.ui.settings

import androidx.annotation.StringRes
import racing.deadbear.wartui.R
import racing.deadbear.wartui.core.SettingsRow

/**
 * A row's label, in the words the Pager uses for the same row. A new row in the binding fails to
 * compile here until the tab labels it.
 */
@StringRes
fun SettingsRow.label(): Int =
    when (this) {
        SettingsRow.WAIT_FOR_FIX -> R.string.settings_row_wait_for_fix
        SettingsRow.REMEMBER_BRIDGE -> R.string.settings_row_remember
        SettingsRow.POOL -> R.string.settings_row_pool
        SettingsRow.PLANNER -> R.string.settings_row_planner
        SettingsRow.SPARSE_NODES -> R.string.settings_row_sparse_nodes
        SettingsRow.FAN -> R.string.settings_row_fan
        SettingsRow.BLUETOOTH -> R.string.settings_row_bluetooth
        SettingsRow.WARDRIVE_ESP -> R.string.settings_row_wardrive_esp
        SettingsRow.SD_LOG -> R.string.settings_row_sd_log
        SettingsRow.SD_SPEED -> R.string.settings_row_sd_speed
        SettingsRow.GPS_RATE -> R.string.settings_row_gps_rate
    }
