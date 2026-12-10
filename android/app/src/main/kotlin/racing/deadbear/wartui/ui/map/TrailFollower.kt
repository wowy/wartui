package racing.deadbear.wartui.ui.map

import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.TrailSegment

/** The trail as the follower holds it, for the delta's [epoch] and [rev]. */
data class Trail(
    val epoch: UInt,
    val rev: ULong,
    val closed: List<DrawnSegment>,
    val open: DrawnSegment?,
)

/**
 * Follows the app core's trail stream into [trail]. The core holds nothing per caller: the
 * follower says what it holds, the last delta's epoch and rev and the last closed seq, and the
 * core answers with what it lacks (`crates/wartui-ffi/README.md` § "The app core").
 */
class TrailFollower(
    private val core: AppCore,
) {
    private val state = MutableStateFlow<Trail?>(null)

    /** Null until the first delta. */
    val trail: StateFlow<Trail?> = state.asStateFlow()

    /** Asks until the core shuts down, from epoch 0, seq 0 and rev 0. */
    suspend fun run() {
        var held: Trail? = null
        while (true) {
            val epoch = held?.epoch ?: 0u
            val afterSeq = held?.closed?.lastOrNull()?.seq ?: 0u
            val rev = held?.rev ?: 0uL
            val delta = core.nextTrail(epoch, afterSeq, rev) ?: return
            val next = held.then(delta)
            held = next
            state.value = next
        }
    }
}

private fun Trail?.then(delta: TrailDelta): Trail {
    val added = delta.closed.map { it.drawn() }
    val closed = if (delta.reset || this == null) added else closed + added
    return Trail(epoch = delta.epoch, rev = delta.rev, closed = closed, open = delta.open?.drawn())
}

private fun TrailSegment.drawn() = DrawnSegment(seq = seq, points = points.map { LatLon(it.lat, it.lon) }, heat = heat.toKit())
