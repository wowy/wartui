package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Stage

/**
 * Whether a capture from the phone's own radios runs or stops, with no device. The core refuses
 * anything that would open a link then. The link's kind says it, never the stage alone: a capture
 * over a device passes through the same ones.
 */
fun AppModel.runsWithNoDevice(): Boolean =
    when (stage) {
        Stage.WAITING_FOR_FIX, Stage.SCANNING, Stage.STOPPING -> link.kind == null
        Stage.NO_BRIDGE, Stage.CONNECTING, Stage.IDLE, Stage.SUMMARY, Stage.UPDATING -> false
    }

/**
 * Whether the app is in a capture with no device, from its start until the operator leaves its
 * summary. At that summary the core takes every device intent, as it does with nothing connected.
 */
fun AppModel.inCaptureWithNoDevice(): Boolean = runsWithNoDevice() || (stage == Stage.SUMMARY && link.kind == null)
