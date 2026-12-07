package racing.deadbear.wartui.terminal

/** The text size a terminal opens at. */
object TextFit {
    /** The narrowest screen the view lays itself out for (`crates/wartui/README.md`). */
    const val COLUMNS = 58

    /**
     * The largest text size from [maxPx] down to [minPx], in pixels, at which [COLUMNS] columns
     * fit across [widthPx]. [advanceAt] is one character's width at a size.
     *
     * Each size is measured, because a font's width does not scale evenly with its size.
     */
    fun sizeFor(
        widthPx: Int,
        minPx: Int,
        maxPx: Int,
        advanceAt: (sizePx: Int) -> Float,
    ): Int {
        for (size in maxPx downTo minPx + 1) {
            val advance = advanceAt(size)
            if (advance > 0f && (widthPx / advance).toInt() >= COLUMNS) return size
        }
        return minPx
    }
}
