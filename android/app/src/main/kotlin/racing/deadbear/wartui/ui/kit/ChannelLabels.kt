package racing.deadbear.wartui.ui.kit

import kotlin.math.roundToInt

/** Where a bar is drawn, in pixels from the chart's left edge. */
internal data class BarSpan(
    val left: Int,
    val right: Int,
)

/** A channel's number under the bars, and where its left edge is, in pixels. */
internal data class ChannelLabel(
    val text: String,
    val x: Int,
)

/**
 * Where each of [bars] goes in a chart [width] pixels wide, [gap] apart and [bandGap] more before
 * each band but the first. The gaps are exact and the bars take up the rounding, a pixel each,
 * since a pixel shows more in a gap than in a bar.
 */
internal fun barSpans(
    bars: List<ChannelBar>,
    width: Int,
    gap: Int,
    bandGap: Int,
): List<BarSpan> {
    val before = bars.mapIndexed { i, bar -> if (i == 0) 0 else gap + if (bar.startsBand) bandGap else 0 }
    val filled = (width - before.sum()).coerceAtLeast(0).toFloat()
    var gaps = 0
    return bars.indices.map { i ->
        gaps += before[i]
        BarSpan(
            left = gaps + (filled * i / bars.size).roundToInt(),
            right = gaps + (filled * (i + 1) / bars.size).roundToInt(),
        )
    }
}

/**
 * The labels under [bars], drawn at [spans] in a chart [width] pixels wide. [widthOf] measures a
 * label in the chart's style.
 *
 * They are placed in order of priority: each band's first channel at its bar's left edge, the last
 * channel ending at its bar's right edge, then each guide at its bar's left edge. Guides need two
 * characters per bar: with less, their labels would crowd the bands'. A label that would run past
 * the chart's edge, or come within a character of one already placed, is left out: part of a
 * channel's number reads as another channel.
 */
internal fun channelLabels(
    bars: List<ChannelBar>,
    spans: List<BarSpan>,
    width: Int,
    widthOf: (String) -> Int,
): List<ChannelLabel> {
    val char = widthOf("0")
    val pitch = spans.zipWithNext { bar, next -> next.left - bar.left }.minOrNull() ?: 0
    val placed = mutableListOf<ChannelLabel>()

    fun place(
        text: String,
        x: Int,
    ) {
        val end = x + widthOf(text)
        val fits = x >= 0 && end <= width
        val clear = placed.all { end + char <= it.x || it.x + widthOf(it.text) + char <= x }
        // The last channel may start a band or be a guide too: it is named once.
        val named = placed.any { it.text == text }
        if (fits && clear && !named) placed += ChannelLabel(text, x)
    }

    val drawn = bars.zip(spans)
    drawn.filter { (bar, _) -> bar.startsBand }.forEach { (bar, span) -> place(bar.label, span.left) }
    drawn.lastOrNull()?.let { (bar, span) -> place(bar.label, span.right - widthOf(bar.label)) }
    if (pitch >= 2 * char) {
        drawn.filter { (bar, _) -> bar.guide }.forEach { (bar, span) -> place(bar.label, span.left) }
    }
    return placed.sortedBy { it.x }
}
