package racing.deadbear.wartui.ui.kit

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test

class ChannelLabelsTest {
    private val all = bars((1..13) + (36..64 step 4) + (100..144 step 4) + (149..177 step 4))
    private val us = bars((1..11) + (36..64 step 4) + (100..144 step 4) + (149..165 step 4))
    private val eu = bars((1..13) + (36..64 step 4) + (100..140 step 4))

    @Test
    fun `channel labels name band starts and the last channel when bars are a character apart`() {
        val labels = labels(all, pitch = CHAR)

        assertEquals(listOf("1", "36", "100", "149", "177"), labels.map { it.text })
    }

    @Test
    fun `channel labels start at their bar and the last ends at its bar`() {
        val spans = barSpans(all, widthFor(all, CHAR), GAP, BAND_GAP)
        val labels = labels(all, pitch = CHAR)

        assertEquals(spans[13].left, labels.first { it.text == "36" }.x)
        assertEquals(spans.last().right - 3 * CHAR, labels.last().x)
    }

    @Test
    fun `channel labels leave guides out when bars are just under two characters apart`() {
        val labels = labels(all, pitch = 2 * CHAR - 1)

        assertEquals(listOf("1", "36", "100", "149", "177"), labels.map { it.text })
    }

    @Test
    fun `channel labels add guides when bars are two characters apart`() {
        val labels = labels(all, pitch = 2 * CHAR)

        assertEquals(
            listOf("1", "6", "11", "36", "52", "100", "116", "132", "149", "165", "177"),
            labels.map { it.text },
        )
    }

    @Test
    fun `channel labels leave a guide out when it would crowd the last channel`() {
        val labels = labels(eu, pitch = 2 * CHAR)

        assertEquals(listOf("1", "6", "11", "36", "52", "100", "116", "140"), labels.map { it.text })
    }

    @Test
    fun `channel labels name the last channel once when it is a guide with room for two`() {
        val labels = labels(us, pitch = 8 * CHAR)

        assertEquals(1, labels.count { it.text == "165" })
    }

    @Test
    fun `channel labels are dropped rather than overlapped when characters are twice as wide`() {
        val wide = 2 * CHAR
        val labels = labels(all, pitch = CHAR, char = wide)

        assertEquals(listOf("1", "36", "100", "149"), labels.map { it.text })
        labels.zipWithNext().forEach { (a, b) ->
            assertTrue(a.x + a.text.length * wide + wide <= b.x, "$a crowds $b")
        }
    }

    @Test
    fun `channel labels are empty when there are no bars`() {
        assertEquals(emptyList<BarSpan>(), barSpans(emptyList(), 300, GAP, BAND_GAP))
        assertEquals(emptyList<ChannelLabel>(), channelLabels(emptyList(), emptyList(), 300) { it.length * CHAR })
    }

    @Test
    fun `bar spans fill the width and keep every gap exact when bars do not divide it`() {
        val spans = barSpans(all, 861, GAP, BAND_GAP)

        assertEquals(0, spans.first().left)
        assertEquals(861, spans.last().right)
        val gaps = spans.zipWithNext { a, b -> b.left - a.right }
        assertEquals(all.drop(1).map { if (it.startsBand) GAP + BAND_GAP else GAP }, gaps)
        val widths = spans.map { it.right - it.left }
        assertTrue(widths.max() - widths.min() <= 1, "$widths")
    }

    /** The labels where each bar starts [pitch] after the one before, in a face [char] wide. */
    private fun labels(
        bars: List<ChannelBar>,
        pitch: Int,
        char: Int = CHAR,
    ): List<ChannelLabel> {
        val width = widthFor(bars, pitch)
        return channelLabels(bars, barSpans(bars, width, GAP, BAND_GAP), width) { it.length * char }
    }

    private fun widthFor(
        bars: List<ChannelBar>,
        pitch: Int,
    ): Int = bars.size * pitch - GAP + bars.drop(1).count { it.startsBand } * BAND_GAP

    private fun bars(channels: List<Int>): List<ChannelBar> =
        channels.map {
            ChannelBar(
                label = it.toString(),
                height = 0f,
                startsBand = it in setOf(1, 36, 100, 149),
                guide = it in setOf(6, 11, 52, 116, 132, 165),
            )
        }

    private companion object {
        const val CHAR = 10
        const val GAP = 2
        const val BAND_GAP = 6
    }
}
