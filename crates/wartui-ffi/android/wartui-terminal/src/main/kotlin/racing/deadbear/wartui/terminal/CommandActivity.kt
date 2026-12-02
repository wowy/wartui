package racing.deadbear.wartui.terminal

/**
 * A terminal running one `wartui` command, its arguments in [COMMAND], with no shell.
 *
 * Not exported: another app could otherwise run `wartui` with arguments of its choosing. The
 * app's own test starts it.
 */
class CommandActivity : TerminalActivity() {
    override fun command(): List<String> = intent.getStringArrayExtra(COMMAND)?.toList() ?: emptyList()

    companion object {
        /** A string array: the arguments after `wartui`. */
        const val COMMAND = "racing.deadbear.wartui.terminal.COMMAND"
    }
}
