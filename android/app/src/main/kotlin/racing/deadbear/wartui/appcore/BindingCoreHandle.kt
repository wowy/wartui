package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.AppModelNumbered
import racing.deadbear.wartui.core.Rejected
import racing.deadbear.wartui.core.WartuiApp
import racing.deadbear.wartui.core.WartuiIntent

/** [CoreHandle] over the binding's [WartuiApp]: the one class in the app that names it. */
class BindingCoreHandle(
    private val app: WartuiApp,
) : CoreHandle {
    override fun model(): AppModelNumbered = app.model()

    override suspend fun nextModel(after: ULong): AppModelNumbered? = app.nextModel(after)

    override fun send(intent: WartuiIntent): Sent =
        try {
            app.send(intent)
            Sent.Taken
        } catch (rejected: Rejected) {
            when (rejected) {
                is Rejected.ShutDown -> Sent.ShutDown
            }
        }

    override suspend fun shutdown() = app.shutdown()
}
