package racing.deadbear.wartui.platform.health

import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.core.Health

@ExtendWith(MockitoExtension::class)
class HealthReaderTest {
    @Mock private lateinit var battery: BatterySource

    @Test
    fun `health reader leaves field absent when phone cannot read it`() {
        // The platform's marks for a property it cannot read, and no battery broadcast held.
        whenever(battery.capacity()).thenReturn(Int.MIN_VALUE)
        whenever(battery.currentNow()).thenReturn(Int.MIN_VALUE)
        whenever(battery.changed()).thenReturn(null)

        val health = HealthReader(battery).read()

        assertEquals(Health(throttled = null, socTempMc = null, batteryMv = null, batteryMa = null, batteryPct = null), health)
    }

    @Test
    fun `health reader converts units when battery reports`() {
        whenever(battery.capacity()).thenReturn(76)
        // Discharging, as most phones sign it.
        whenever(battery.currentNow()).thenReturn(-412_345)
        whenever(battery.changed()).thenReturn(BatteryChanged(voltageMv = 3_912, temperatureTenthsC = 314))

        val health = HealthReader(battery).read()

        assertEquals(
            Health(throttled = null, socTempMc = 31_400, batteryMv = 3_912, batteryMa = -412, batteryPct = 76u),
            health,
        )
    }
}
