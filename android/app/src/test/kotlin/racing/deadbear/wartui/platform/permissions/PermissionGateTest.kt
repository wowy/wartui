package racing.deadbear.wartui.platform.permissions

import android.Manifest
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.async
import kotlinx.coroutines.launch
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.never
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class PermissionGateTest {
    @Mock private lateinit var platform: PermissionPlatform

    @Mock private lateinit var asked: AskedStore

    /** The system permissions the operator has granted. */
    private val granted = HashSet<String>()

    private val bluetooth = listOf(Manifest.permission.BLUETOOTH_SCAN, Manifest.permission.BLUETOOTH_CONNECT)

    private fun grantsFromSet() {
        whenever(platform.granted(any())).thenAnswer { it.getArgument<String>(0) in granted }
    }

    @Test
    fun `permission gate asks for bluetooth when not granted`() =
        runTest {
            grantsFromSet()
            // The operator allows both in the system's request.
            whenever { platform.request(bluetooth) }.thenAnswer {
                granted.addAll(bluetooth)
                true
            }
            val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

            val grant = gate.request(AppPermission.Bluetooth)

            assertEquals(Grant.Granted, grant)
            assertEquals(Grant.Granted, gate.state.value.bluetooth)
            verify(asked).markAsked(AppPermission.Bluetooth)
        }

    @Test
    fun `permission gate waits to ask when another system prompt is up`() =
        runTest {
            grantsFromSet()
            whenever { platform.request(bluetooth) }.thenReturn(true)
            // Android's USB dialog, which a request opened over it would hide.
            val prompts = SystemPrompts()
            val answered = CompletableDeferred<Unit>()
            launch { prompts.alone { answered.await() } }
            runCurrent()
            val gate = PlatformPermissionGate(platform, asked, prompts)

            val grant = async { gate.request(AppPermission.Bluetooth) }
            runCurrent()
            verifyBlocking(platform, never()) { request(any()) }
            answered.complete(Unit)

            grant.await()
            verifyBlocking(platform) { request(bluetooth) }
        }

    @Test
    fun `permission gate keeps not asked when the system dialog was dismissed`() =
        runTest {
            grantsFromSet()
            // The operator backs out of the system's request, which answers nothing.
            whenever { platform.request(bluetooth) }.thenReturn(false)
            val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

            val grant = gate.request(AppPermission.Bluetooth)

            assertEquals(Grant.NotAsked, grant)
            verify(asked, never()).markAsked(any())
        }

    @Test
    fun `permission gate reports location denied when only coarse is granted`() {
        grantsFromSet()
        // The operator picked approximate in the system's request.
        granted.add(Manifest.permission.ACCESS_COARSE_LOCATION)

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(Grant.Denied, gate.state.value.location)
    }

    @Test
    fun `permission gate reports location denied for good when precise was refused for good over approximate`() {
        grantsFromSet()
        // Approximate held and precise refused twice: Android shows no dialog and no rationale.
        granted.add(Manifest.permission.ACCESS_COARSE_LOCATION)
        whenever(asked.asked(any())).thenAnswer { it.getArgument<AppPermission>(0) == AppPermission.Location }

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(Grant.DeniedForGood, gate.state.value.location)
    }

    @Test
    fun `permission gate reports location denied when the system still offers precise over approximate`() {
        grantsFromSet()
        // Precise refused once: the system explains before it asks again.
        granted.add(Manifest.permission.ACCESS_COARSE_LOCATION)
        whenever(platform.showsRationale(any())).thenAnswer { it.getArgument<String>(0) == Manifest.permission.ACCESS_FINE_LOCATION }

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(Grant.Denied, gate.state.value.location)
    }

    @Test
    fun `permission gate reads approximate when only coarse is granted`() {
        grantsFromSet()
        granted.add(Manifest.permission.ACCESS_COARSE_LOCATION)

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertTrue(gate.state.value.approximate)
    }

    @Test
    fun `permission gate reads not approximate when fine is granted`() {
        grantsFromSet()
        granted.addAll(listOf(Manifest.permission.ACCESS_FINE_LOCATION, Manifest.permission.ACCESS_COARSE_LOCATION))

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertFalse(gate.state.value.approximate)
    }

    @Test
    fun `permission gate reads not approximate when no location is granted`() {
        grantsFromSet()

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertFalse(gate.state.value.approximate)
    }

    @Test
    fun `permission gate reports not asked when nothing was asked yet`() {
        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(PermissionState(Grant.NotAsked, Grant.NotAsked, Grant.NotAsked), gate.state.value)
    }

    @Test
    fun `permission gate reports denied for good when asked before and system shows no rationale`() {
        // Android reads this the same as never asked: not granted, and no rationale.
        whenever(asked.asked(any())).thenAnswer { it.getArgument<AppPermission>(0) == AppPermission.Bluetooth }

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(Grant.DeniedForGood, gate.state.value.bluetooth)
    }

    @Test
    fun `permission gate reads notifications as granted when post notifications is granted`() {
        grantsFromSet()
        granted.add(Manifest.permission.POST_NOTIFICATIONS)

        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        assertEquals(Grant.Granted, gate.state.value.notifications)
    }

    @Test
    fun `permission gate reads grants again when refreshed`() {
        grantsFromSet()
        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())
        assertEquals(Grant.NotAsked, gate.state.value.bluetooth)

        // The operator allows Nearby devices in system settings.
        granted.addAll(bluetooth)
        gate.refresh()

        assertEquals(Grant.Granted, gate.state.value.bluetooth)
    }
}
