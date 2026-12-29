package racing.deadbear.wartui.service

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.MethodSource
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionState

class ServiceTypeTest {
    @Test
    fun `capture service types leave location out when it is not granted`() {
        val types = serviceTypes(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted), LinkOver.BLUETOOTH, Stage.SCANNING)

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    @Test
    fun `capture service types leave location out when only approximate is granted`() {
        // The feed refuses an approximate fix, so the grant keeps nothing alive.
        val types =
            serviceTypes(
                PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true),
                LinkOver.BLUETOOTH,
                Stage.SCANNING,
            )

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    @Test
    fun `capture service types allow connected device when link is usb`() {
        val permissions = PermissionState(Grant.NotAsked, Grant.Denied, Grant.Granted)

        assertEquals(setOf(ServiceType.ConnectedDevice), serviceTypes(permissions, LinkOver.USB, Stage.SCANNING))
        // A simulated device is none, and neither Bluetooth nor no link brings a grant of its own.
        for (link in listOf(LinkOver.SIMULATED, LinkOver.BLUETOOTH, null)) {
            assertEquals(emptySet<ServiceType>(), serviceTypes(permissions, link, Stage.SCANNING))
        }
    }

    @Test
    fun `capture service types are location alone when capture has no device and no bluetooth grant`() {
        val types = serviceTypes(PermissionState(Grant.Denied, Grant.Granted, Grant.Granted), link = null, Stage.SCANNING)

        assertEquals(setOf(ServiceType.Location), types)
    }

    @Test
    fun `capture service types are empty when location is approximate with no device and no bluetooth grant`() {
        val permissions = PermissionState(Grant.Denied, Grant.Denied, Grant.Granted, approximate = true)

        assertEquals(emptySet<ServiceType>(), serviceTypes(permissions, link = null, Stage.SCANNING))
    }

    @ParameterizedTest
    @MethodSource("locationGrants")
    fun `capture service types leave location out when updating whatever the location grant`(location: Grant) {
        val types = serviceTypes(PermissionState(Grant.Granted, location, Grant.Granted), LinkOver.BLUETOOTH, Stage.UPDATING)

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    @Test
    fun `capture service types allow connected device when updating over usb without bluetooth`() {
        val types = serviceTypes(PermissionState(Grant.Denied, Grant.Granted, Grant.Granted), LinkOver.USB, Stage.UPDATING)

        assertEquals(setOf(ServiceType.ConnectedDevice), types)
    }

    private companion object {
        @JvmStatic
        fun locationGrants(): List<Grant> = listOf(Grant.Granted, Grant.Denied)
    }
}
