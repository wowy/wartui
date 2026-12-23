package racing.deadbear.wartui.source

import racing.deadbear.wartui.appcore.benchMs

// How both pumps' bench lines write a number.

/** The value at [q] of a sorted list, its rank rounded down; null when empty. */
internal fun List<Double>.quantile(q: Double): Double? = if (isEmpty()) null else this[((size - 1) * q).toInt()]

/** [value] in milliseconds, or a dash for none. */
internal fun ms(value: Double?): String = value?.let(::benchMs) ?: "-"
