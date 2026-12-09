package racing.deadbear.wartui.service

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

class ServiceTypeTest {
    @Test
    fun `capture service types leave location out when it is not granted`() {
        val types = serviceTypes(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted))

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    @Test
    fun `capture service types leave location out when only approximate is granted`() {
        // The feed refuses an approximate fix, so the grant keeps nothing alive.
        val types = serviceTypes(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true))

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }
}
