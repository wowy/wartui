package racing.deadbear.wartui.terminal

import android.app.Activity
import android.content.ClipData
import android.content.ClipboardManager
import android.content.pm.PackageManager
import android.graphics.Paint
import android.graphics.Typeface
import android.os.Bundle
import android.util.Log
import android.util.TypedValue
import android.view.KeyEvent
import android.view.MotionEvent
import android.view.ViewGroup.LayoutParams.MATCH_PARENT
import android.view.ViewGroup.LayoutParams.WRAP_CONTENT
import android.view.WindowInsets
import android.view.inputmethod.InputMethodManager
import android.widget.LinearLayout
import com.termux.terminal.TerminalEmulator
import com.termux.terminal.TerminalSession
import com.termux.terminal.TerminalSessionClient
import com.termux.view.TerminalView
import com.termux.view.TerminalViewClient
import racing.deadbear.wartui.gatt.AndroidStack

/**
 * The terminal: Termux's widget over a session of the shell, with a row of keys under it.
 *
 * The session outlives this activity ([TerminalHost]). The view is all it owns.
 */
open class TerminalActivity : Activity() {
    /** What the session runs: nothing for the shell. */
    protected open fun command(): List<String>? = null

    lateinit var session: TerminalSession
        private set
    private lateinit var terminal: TerminalView
    private lateinit var keys: KeyRow
    private val clients = Clients()
    private var textPx = 0

    /** The operator chose the text's size, so the fit to the width leaves it alone. */
    private var pinched = false

    override fun onCreate(saved: Bundle?) {
        super.onCreate(saved)
        terminal = TerminalView(this, null)
        keys =
            KeyRow(this) { keyCode ->
                val mod = if (keys.takeControl()) KEYMOD_CTRL else 0
                terminal.handleKeyCode(keyCode, mod)
            }
        val root =
            LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                addView(terminal, LinearLayout.LayoutParams(MATCH_PARENT, 0, 1f))
                addView(keys, LinearLayout.LayoutParams(MATCH_PARENT, WRAP_CONTENT))
                // The window draws edge to edge, so the bars and the keyboard cover what is not
                // moved out from under them.
                setOnApplyWindowInsetsListener { view, insets ->
                    val bars =
                        insets.getInsets(
                            WindowInsets.Type.systemBars() or WindowInsets.Type.ime() or WindowInsets.Type.displayCutout(),
                        )
                    view.setPadding(bars.left, bars.top, bars.right, bars.bottom)
                    WindowInsets.CONSUMED
                }
            }
        setContentView(root)

        // Only an activity can ask for Bluetooth, and the binary asks for the radio from a
        // socket. So the app asks as it opens, once, and not again on a rotation. The USB
        // dialog waits for the answer, since it is lost behind the app when this one opens
        // over it. The hold is set before the session, whose start asks for an attached bridge.
        val missing = AndroidStack.PERMISSIONS.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }
        val asking = saved == null && missing.isNotEmpty()
        if (asking) TerminalHost.holdUsbDialog(this)

        terminal.setTerminalViewClient(clients)
        // A size the operator pinched outlives the activity, as the session does. Otherwise the
        // text is fitted to the screen here, so the widget has a size to open with, and again to
        // the widget's own width once it is laid out, which the bars and a cutout make narrower.
        val kept = TerminalHost.textSize(command())
        pinched = kept != null
        textPx = kept ?: fittedTextSize(resources.displayMetrics.widthPixels)
        terminal.setTextSize(textPx)
        terminal.addOnLayoutChangeListener { _, left, _, right, _, oldLeft, _, oldRight, _ ->
            val width = right - left
            if (pinched || width <= 0 || width == oldRight - oldLeft) return@addOnLayoutChangeListener
            val fitted = fittedTextSize(width)
            if (fitted != textPx) {
                textPx = fitted
                terminal.setTextSize(textPx)
            }
        }
        session = TerminalHost.session(this, command(), clients)
        terminal.attachSession(session)
        terminal.isFocusable = true
        terminal.isFocusableInTouchMode = true
        terminal.requestFocus()

        if (asking) requestPermissions(missing.toTypedArray(), 0)
    }

    /** The Bluetooth dialog is answered, either way, so the USB dialog can open. */
    override fun onRequestPermissionsResult(
        request: Int,
        permissions: Array<String>,
        results: IntArray,
    ) {
        super.onRequestPermissionsResult(request, permissions, results)
        TerminalHost.releaseUsbDialog(this)
    }

    override fun onDestroy() {
        TerminalHost.detach(command(), clients)
        super.onDestroy()
    }

    /** The text size at which the view's narrowest layout fits across [widthPx]. */
    private fun fittedTextSize(widthPx: Int): Int {
        // The widget's own paint, so a size is measured as the widget will draw it.
        val paint =
            Paint().apply {
                typeface = Typeface.MONOSPACE
                isAntiAlias = true
            }
        return TextFit.sizeFor(widthPx, sp(MIN_TEXT_SP), sp(MAX_TEXT_SP)) { size ->
            paint.textSize = size.toFloat()
            paint.measureText("X")
        }
    }

    /** [value] scaled pixels, in pixels, at the text scale the operator has set. */
    private fun sp(value: Int): Int =
        TypedValue.applyDimension(TypedValue.COMPLEX_UNIT_SP, value.toFloat(), resources.displayMetrics).toInt()

    private fun showKeyboard() {
        terminal.requestFocus()
        getSystemService(InputMethodManager::class.java).showSoftInput(terminal, 0)
    }

    /** The widget's two clients: what it asks of its host, and what a session tells it. */
    private inner class Clients :
        TerminalViewClient,
        TerminalSessionClient {
        override fun onTextChanged(changed: TerminalSession) = terminal.onScreenUpdated()

        override fun onTitleChanged(changed: TerminalSession) {}

        /** The widget has printed that the process ended. Enter then closes the terminal. */
        override fun onSessionFinished(finished: TerminalSession) {}

        override fun onCopyTextToClipboard(
            from: TerminalSession,
            text: String,
        ) {
            getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("wartui", text))
        }

        override fun onPasteTextFromClipboard(into: TerminalSession) {
            val clip = getSystemService(ClipboardManager::class.java).primaryClip ?: return
            if (clip.itemCount == 0) return
            val text = clip.getItemAt(0).coerceToText(this@TerminalActivity) ?: return
            into.emulator?.paste(text.toString())
        }

        override fun onBell(from: TerminalSession) {}

        override fun onColorsChanged(changed: TerminalSession) = terminal.invalidate()

        override fun onTerminalCursorStateChange(visible: Boolean) {}

        override fun getTerminalCursorStyle(): Int = TerminalEmulator.DEFAULT_TERMINAL_CURSOR_STYLE

        /** A pinch past a tenth changes the text by one step. */
        override fun onScale(scale: Float): Float {
            if (scale in 0.9f..1.1f) return scale
            val step = if (scale > 1f) 1 else -1
            val pixels =
                resources.displayMetrics.density
                    .toInt()
                    .coerceAtLeast(1)
            textPx = (textPx + step * pixels).coerceIn(sp(MIN_TEXT_SP), sp(LARGEST_TEXT_SP))
            pinched = true
            TerminalHost.keepTextSize(command(), textPx)
            terminal.setTextSize(textPx)
            return 1f
        }

        override fun onSingleTapUp(event: MotionEvent) = showKeyboard()

        override fun shouldBackButtonBeMappedToEscape() = false

        override fun shouldEnforceCharBasedInput() = false

        override fun shouldUseCtrlSpaceWorkaround() = false

        /** The widget gives the keyboard no input connection unless this holds. */
        override fun isTerminalViewSelected() = true

        override fun copyModeChanged(copyMode: Boolean) {}

        override fun onKeyDown(
            keyCode: Int,
            event: KeyEvent,
            current: TerminalSession,
        ): Boolean {
            if (current.isRunning || keyCode != KeyEvent.KEYCODE_ENTER) return false
            TerminalHost.end(command())
            finish()
            return true
        }

        override fun onKeyUp(
            keyCode: Int,
            event: KeyEvent,
        ) = false

        override fun onLongPress(event: MotionEvent) = false

        override fun readControlKey() = keys.takeControl()

        override fun readAltKey() = false

        override fun readShiftKey() = false

        override fun readFnKey() = false

        override fun onCodePoint(
            codePoint: Int,
            ctrlDown: Boolean,
            current: TerminalSession,
        ) = false

        override fun onEmulatorSet() {}

        override fun logError(
            tag: String,
            message: String,
        ) {
            Log.e(tag, message)
        }

        override fun logWarn(
            tag: String,
            message: String,
        ) {
            Log.w(tag, message)
        }

        override fun logInfo(
            tag: String,
            message: String,
        ) {
            Log.i(tag, message)
        }

        override fun logDebug(
            tag: String,
            message: String,
        ) {
            Log.d(tag, message)
        }

        override fun logVerbose(
            tag: String,
            message: String,
        ) {
            Log.v(tag, message)
        }

        override fun logStackTraceWithMessage(
            tag: String,
            message: String,
            e: Exception,
        ) {
            Log.e(tag, message, e)
        }

        override fun logStackTrace(
            tag: String,
            e: Exception,
        ) {
            Log.e(tag, "", e)
        }
    }

    private companion object {
        /** The widget's own value for a held Ctrl (`KeyHandler.KEYMOD_CTRL`). */
        const val KEYMOD_CTRL = 0x40000000

        const val MIN_TEXT_SP = 8

        /** The largest size a terminal opens at, on a screen wide enough for more. */
        const val MAX_TEXT_SP = 14

        /** The largest a pinch reaches. */
        const val LARGEST_TEXT_SP = 28
    }
}
