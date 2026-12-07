package racing.deadbear.wartui.terminal

import android.content.Context
import android.view.KeyEvent
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.widget.Button
import android.widget.LinearLayout
import android.widget.ToggleButton

/**
 * The keys a phone's keyboard lacks and the view needs: Esc, Tab, Ctrl and the arrows.
 *
 * Each key reaches the terminal as its key code, so the terminal encodes it for the mode the
 * program has set. Ctrl holds for the one key typed after it.
 */
class KeyRow(
    context: Context,
    private val send: (keyCode: Int) -> Unit,
) : LinearLayout(context) {
    private val ctrl =
        ToggleButton(context).apply {
            textOn = "Ctrl"
            textOff = "Ctrl"
            isChecked = false
            isAllCaps = false
        }

    init {
        orientation = HORIZONTAL
        key("Esc", KeyEvent.KEYCODE_ESCAPE)
        key("Tab", KeyEvent.KEYCODE_TAB)
        addView(ctrl, cell())
        key("←", KeyEvent.KEYCODE_DPAD_LEFT)
        key("↓", KeyEvent.KEYCODE_DPAD_DOWN)
        key("↑", KeyEvent.KEYCODE_DPAD_UP)
        key("→", KeyEvent.KEYCODE_DPAD_RIGHT)
    }

    /** Whether Ctrl is held for the key being typed, which lets it go. */
    fun takeControl(): Boolean {
        val held = ctrl.isChecked
        ctrl.isChecked = false
        return held
    }

    private fun key(
        label: String,
        keyCode: Int,
    ) {
        val button =
            Button(context).apply {
                text = label
                isAllCaps = false
                // A key press must not take the focus, and the keyboard with it, from the terminal.
                isFocusable = false
                setOnClickListener { send(keyCode) }
            }
        addView(button, cell())
    }

    private fun cell() = LayoutParams(0, WRAP_CONTENT, 1f)
}
