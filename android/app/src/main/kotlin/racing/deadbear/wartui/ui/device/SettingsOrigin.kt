package racing.deadbear.wartui.ui.device

/**
 * Where the device settings page was opened from. Leaving the page returns the operator there,
 * so the Settings tab's `device settings` row is a round trip, not a jump to another tab.
 */
enum class SettingsOrigin {
    /** The gear on the Device tab's device card. */
    Card,

    /** The Settings tab's `device settings` row. */
    SettingsTab,
}
