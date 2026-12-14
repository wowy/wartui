package racing.deadbear.wartui.platform.location

import android.Manifest
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.flow.MutableSharedFlow
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyNoInteractions
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.FeedLoss
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.Wants
import racing.deadbear.wartui.platform.permissions.AskedStore
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.PermissionPlatform
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.PlatformPermissionGate
import racing.deadbear.wartui.platform.permissions.SystemPrompts

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class LocationPumpTest {
    @Mock private lateinit var source: LocationSource

    @Mock private lateinit var sink: LocationSink

    private val events = MutableSharedFlow<SourceEvent>()

    private val wanting = appModel().copy(wants = Wants(location = true, keepAlive = false))

    private fun permissions(location: Grant) = MutableStateFlow(PermissionState(Grant.Granted, location, Grant.Granted))

    private fun TestScope.pump(
        permissions: StateFlow<PermissionState>,
        models: StateFlow<AppModel>,
    ) {
        LocationPump(source, sink, permissions, models, { WALL_MS }, { ELAPSED_NS }, backgroundScope)
        runCurrent()
    }

    @Test
    fun `location pump starts updates when model wants location`() =
        runTest {
            whenever(source.hasProvider).thenReturn(true)
            whenever(source.updates()).thenReturn(events)

            pump(permissions(Grant.Granted), MutableStateFlow(wanting))
            val fix = PlatformFix(10.0, -40.0, accuracyM = 8.0, mslAltitudeM = null, elapsedRealtimeNanos = 1_000_000_000L, mock = false)
            events.emit(SourceEvent.Fix(fix))
            runCurrent()

            assertEquals(1, events.subscriptionCount.value)
            verify(sink).push(fixOf(fix, WALL_MS, ELAPSED_NS))
        }

    @Test
    fun `location pump stops updates when model no longer wants location`() =
        runTest {
            whenever(source.hasProvider).thenReturn(true)
            whenever(source.updates()).thenReturn(events)
            val models = MutableStateFlow(wanting)
            pump(permissions(Grant.Granted), models)
            assertEquals(1, events.subscriptionCount.value)

            models.value = appModel()
            runCurrent()

            assertEquals(0, events.subscriptionCount.value)
        }

    @Test
    fun `location pump reports denied when permission is refused`() =
        runTest {
            pump(permissions(Grant.DeniedForGood), MutableStateFlow(wanting))

            verify(sink).lost(FeedLoss.DENIED)
            verify(sink, never()).lost(FeedLoss.APPROXIMATE)
            verifyNoInteractions(source)
        }

    @Test
    fun `location pump reports nothing when permission was never asked`() =
        runTest {
            // The operator has refused nothing: the ask waits for their action.
            pump(permissions(Grant.NotAsked), MutableStateFlow(wanting))

            verifyNoInteractions(sink, source)
        }

    @Test
    fun `location pump reports unavailable when phone has no location provider`() =
        runTest {
            whenever(source.hasProvider).thenReturn(false)

            pump(permissions(Grant.Granted), MutableStateFlow(wanting))

            verify(sink).lost(FeedLoss.UNAVAILABLE)
        }

    @Test
    fun `location pump reports approximate when only approximate is granted`(
        @Mock platform: PermissionPlatform,
        @Mock asked: AskedStore,
    ) = runTest {
        // The operator picked approximate in the system's dialog: every fix would be refused as
        // coarse, so the gate reads it denied, and the pump says precise is what is missing.
        whenever(platform.granted(any())).thenAnswer { it.getArgument<String>(0) == Manifest.permission.ACCESS_COARSE_LOCATION }
        val gate = PlatformPermissionGate(platform, asked, SystemPrompts())

        pump(gate.state, MutableStateFlow(wanting))

        verify(sink).lost(FeedLoss.APPROXIMATE)
        verify(sink, never()).lost(FeedLoss.DENIED)
        verifyNoInteractions(source)
    }

    @Test
    fun `location pump reports each loss once when approximate is revoked`() =
        runTest {
            val permissions = MutableStateFlow(PermissionState(Grant.Granted, Grant.Denied, Grant.Granted, approximate = true))
            val models = MutableStateFlow(wanting)
            pump(permissions, models)

            // The operator takes location away in system settings, and the core's models move on.
            permissions.value = PermissionState(Grant.Granted, Grant.Denied, Grant.Granted)
            runCurrent()
            models.value = wanting.copy(stage = Stage.IDLE)
            runCurrent()

            verify(sink, times(1)).lost(FeedLoss.APPROXIMATE)
            verify(sink, times(1)).lost(FeedLoss.DENIED)
            verifyNoInteractions(source)
        }

    @Test
    fun `location pump reports disabled when provider is switched off`() =
        runTest {
            whenever(source.hasProvider).thenReturn(true)
            whenever(source.updates()).thenReturn(events)
            pump(permissions(Grant.Granted), MutableStateFlow(wanting))

            events.emit(SourceEvent.Provider(enabled = false))
            // Read again while still off: the loss is reported once, as the provider goes off.
            events.emit(SourceEvent.Provider(enabled = false))
            runCurrent()

            verify(sink, times(1)).lost(FeedLoss.DISABLED)
        }

    private companion object {
        const val WALL_MS = 1_700_000_000_000L
        const val ELAPSED_NS = 3_000_000_000L
    }
}
