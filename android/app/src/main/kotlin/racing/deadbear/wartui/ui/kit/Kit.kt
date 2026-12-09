package racing.deadbear.wartui.ui.kit

/**
 * How a line or a tile reads. The kit keeps its own, so it builds without the binding; a screen
 * maps the app core's tone onto this one in one exhaustive `when`.
 */
enum class Tone { Text, Hint, Ok, Notice, Warning, Fault }

/** How busy a stretch of map is, dimmest first. The binding's heat maps onto it as [Tone] does. */
enum class Heat { Zero, Few, Several, Many, Dense }

/** The app's five tabs, in the order the bar shows them. */
enum class Tab { Device, Scan, Map, Captures, Settings }
