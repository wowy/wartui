package racing.deadbear.wartui.ui.shell

import racing.deadbear.wartui.platform.prefs.PhonePrefsState

/**
 * Whether the window keeps the screen on: while the app core keeps a capture alive
 * ([keepAlive]) and the operator's switch is on. Preferences not yet read keep nothing on, so
 * the screen never stays lit on a guess.
 */
fun screenStaysOn(
    keepAlive: Boolean,
    prefs: PhonePrefsState?,
): Boolean = keepAlive && prefs?.keepScreenOn == true
