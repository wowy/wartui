package racing.deadbear.wartui.service

import android.content.Context
import android.os.VibrationAttributes
import android.os.VibrationEffect
import android.os.VibratorManager
import racing.deadbear.wartui.appcore.AppLog

/**
 * [Buzz] on the phone's vibrator: one long pulse for a drop, two short ones for a return, so a
 * driver tells them apart without looking. Each vibrates as an alarm, which a phone on silent in
 * a pocket still delivers.
 */
class AndroidBuzz(
    context: Context,
    private val log: AppLog,
) : Buzz {
    private val vibrator = context.getSystemService(VibratorManager::class.java).defaultVibrator

    override fun drop() {
        log.info("link buzz: drop")
        vibrate(VibrationEffect.createOneShot(DROP_MS, VibrationEffect.DEFAULT_AMPLITUDE))
    }

    override fun back() {
        log.info("link buzz: back")
        vibrate(VibrationEffect.createWaveform(longArrayOf(0, PULSE_MS, PULSE_MS, PULSE_MS), NO_REPEAT))
    }

    private fun vibrate(effect: VibrationEffect) {
        if (!vibrator.hasVibrator()) return
        vibrator.vibrate(effect, VibrationAttributes.createForUsage(VibrationAttributes.USAGE_ALARM))
    }

    private companion object {
        const val DROP_MS = 400L
        const val PULSE_MS = 120L
        const val NO_REPEAT = -1
    }
}
