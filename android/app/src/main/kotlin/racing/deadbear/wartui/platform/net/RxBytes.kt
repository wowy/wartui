package racing.deadbear.wartui.platform.net

import android.net.TrafficStats
import android.os.Process

/** The bytes the app has received over every network since boot, behind an interface for a JVM test. */
fun interface RxBytes {
    /** Null where the phone does not count them. */
    fun received(): Long?
}

/** [RxBytes] from the system's count for the app's uid. */
class TrafficRxBytes : RxBytes {
    override fun received(): Long? = TrafficStats.getUidRxBytes(Process.myUid()).takeUnless { it == TrafficStats.UNSUPPORTED.toLong() }
}
