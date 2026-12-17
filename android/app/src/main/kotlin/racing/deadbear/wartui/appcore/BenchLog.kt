package racing.deadbear.wartui.appcore

import android.util.Log
import java.util.Locale
import kotlin.time.Duration
import kotlin.time.DurationUnit

/**
 * The bench build's measurements, a line each: an event word, then `key=value` pairs, so
 * `tools/android/territory-bench.sh` splits them with awk.
 *
 * A line carries counts, milliseconds, bytes, characters, the zoom and the band. It never carries
 * a latitude, longitude, bound or point: a camera's and a cell's edges say where the operator
 * looks. [line] takes the text as a lambda, so a build without the bench never builds it.
 */
fun interface BenchLog {
    fun line(text: () -> String)
}

/** No bench: the text is never built. */
object NoBenchLog : BenchLog {
    override fun line(text: () -> String) = Unit
}

/** [BenchLog] to Logcat at info, under [BENCH_LOG_TAG] alone, so the tag filter selects it. */
class LogcatBenchLog : BenchLog {
    override fun line(text: () -> String) {
        Log.i(BENCH_LOG_TAG, text())
    }
}

/** The Logcat tag of the bench build's lines: `adb logcat -s wartui-bench`. */
const val BENCH_LOG_TAG = "wartui-bench"

/** Milliseconds to a tenth, in the root locale, so a line reads the same from any phone. */
fun Duration.benchMs(): String = benchMs(toDouble(DurationUnit.MILLISECONDS))

/** [ms] to a tenth, in the root locale. */
fun benchMs(ms: Double): String = String.format(Locale.ROOT, "%.1f", ms)
