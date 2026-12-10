package racing.deadbear.wartui.ui.kit

import androidx.compose.ui.text.TextMeasurer
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.isSpecified
import androidx.compose.ui.unit.sp

/**
 * Font sizes in sp, [base] first, then down in half-sp steps to [floor], which closes the list.
 * Half an sp is too small a step to see, so a label shrinks no further than it has to.
 */
internal fun fontSteps(
    base: Float,
    floor: Float,
): List<Float> {
    val steps = generateSequence(base) { it - FONT_STEP }.takeWhile { it > floor }.toList()
    return steps + floor
}

/**
 * The first of [sizes] at which each of [words] measures no wider than [maxWidth], by [widthAt];
 * the last, the floor, when none does. A word is the unit that must not break, so the widest one
 * decides the size of all.
 */
internal fun fittedSize(
    sizes: List<Float>,
    words: List<String>,
    maxWidth: Int,
    widthAt: (word: String, size: Float) -> Int,
): Float = sizes.firstOrNull { size -> words.all { widthAt(it, size) <= maxWidth } } ?: sizes.last()

/** The words of [text], split where a line may break between them. */
internal fun wordsOf(text: String): List<String> = text.split(WHITESPACE).filter(String::isNotEmpty)

/** [this] at [size] sp, its line height scaled with it, so a shrunk label keeps its spacing. */
internal fun TextStyle.scaledTo(size: Float): TextStyle =
    when {
        size == fontSize.value -> this
        lineHeight.isSpecified -> copy(fontSize = size.sp, lineHeight = lineHeight * (size / fontSize.value))
        else -> copy(fontSize = size.sp)
    }

/** The width of [word] on one line in [style] at [size] sp, in pixels. */
internal fun TextMeasurer.wordWidth(
    word: String,
    style: TextStyle,
    size: Float,
): Int = measure(word, style.scaledTo(size), softWrap = false, maxLines = 1).size.width

private const val FONT_STEP = 0.5f
private val WHITESPACE = Regex("\\s+")
