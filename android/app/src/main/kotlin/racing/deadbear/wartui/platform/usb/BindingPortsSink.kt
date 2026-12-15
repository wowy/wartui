package racing.deadbear.wartui.platform.usb

import racing.deadbear.wartui.core.UsbException
import racing.deadbear.wartui.core.UsbPorts

/** [PortsSink] over the binding's [UsbPorts], the one the app core was started with. */
class BindingPortsSink(
    private val ports: UsbPorts,
) : PortsSink {
    override suspend fun attach(fd: Int): AttachResult =
        try {
            ports.attach(fd)
            AttachResult.Attached
        } catch (refused: UsbException) {
            refusal(refused)
        }

    override fun detach() = ports.detach()
}

/**
 * Who closes the descriptor after [error], by the binding's rule (`crates/wartui-ffi/src/usb.rs`).
 * `NotFound` says the number names no open descriptor, so there is none to close: Android ends a
 * process that closes one that is not open.
 */
internal fun refusal(error: UsbException): AttachResult.Refused =
    when (error) {
        is UsbException.Unsupported, is UsbException.NotUsb -> {
            AttachResult.Refused(stillYours = true, detail = null)
        }

        is UsbException.NotFound -> {
            AttachResult.Refused(stillYours = false, detail = null)
        }

        is UsbException.Device -> {
            AttachResult.Refused(stillYours = false, detail = error.detail)
        }
    }
