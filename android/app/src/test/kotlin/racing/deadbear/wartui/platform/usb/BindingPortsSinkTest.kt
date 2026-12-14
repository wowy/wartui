package racing.deadbear.wartui.platform.usb

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.core.UsbException

class BindingPortsSinkTest {
    @Test
    fun `binding ports sink says still yours when descriptor is not usb`() {
        assertEquals(AttachResult.Refused(stillYours = true, detail = null), refusal(UsbException.NotUsb()))
    }

    @Test
    fun `binding ports sink says still yours when platform has no usb link`() {
        assertEquals(AttachResult.Refused(stillYours = true, detail = null), refusal(UsbException.Unsupported()))
    }

    @Test
    fun `binding ports sink says not yours when no such descriptor is open`() {
        assertEquals(AttachResult.Refused(stillYours = false, detail = null), refusal(UsbException.NotFound()))
    }

    @Test
    fun `binding ports sink says not yours with detail when binding refused the device`() {
        val refused = refusal(UsbException.Device("the device did not give its serial number"))

        assertEquals(AttachResult.Refused(stillYours = false, detail = "the device did not give its serial number"), refused)
    }
}
