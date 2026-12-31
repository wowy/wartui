package racing.deadbear.wartui.ui.settings

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ExperimentalCoroutinesApi
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.test.StandardTestDispatcher
import kotlinx.coroutines.test.TestScope
import kotlinx.coroutines.test.advanceUntilIdle
import kotlinx.coroutines.test.resetMain
import kotlinx.coroutines.test.runCurrent
import kotlinx.coroutines.test.runTest
import kotlinx.coroutines.test.setMain
import org.junit.jupiter.api.AfterEach
import org.junit.jupiter.api.Assertions.assertEquals
import org.junit.jupiter.api.Assertions.assertFalse
import org.junit.jupiter.api.Assertions.assertNull
import org.junit.jupiter.api.Assertions.assertTrue
import org.junit.jupiter.api.BeforeEach
import org.junit.jupiter.api.Test
import org.junit.jupiter.api.extension.ExtendWith
import org.junit.jupiter.params.ParameterizedTest
import org.junit.jupiter.params.provider.EnumSource
import org.mockito.Mock
import org.mockito.junit.jupiter.MockitoExtension
import org.mockito.kotlin.any
import org.mockito.kotlin.argumentCaptor
import org.mockito.kotlin.doSuspendableAnswer
import org.mockito.kotlin.inOrder
import org.mockito.kotlin.never
import org.mockito.kotlin.times
import org.mockito.kotlin.verify
import org.mockito.kotlin.verifyBlocking
import org.mockito.kotlin.whenever
import racing.deadbear.wartui.appcore.AppCore
import racing.deadbear.wartui.appcore.appModel
import racing.deadbear.wartui.appcore.mapModel
import racing.deadbear.wartui.appcore.rowCard
import racing.deadbear.wartui.appcore.settingsModel
import racing.deadbear.wartui.appcore.streetsKeepModel
import racing.deadbear.wartui.appcore.territoryModel
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.Confirm
import racing.deadbear.wartui.core.KeepProgress
import racing.deadbear.wartui.core.KeepRadius
import racing.deadbear.wartui.core.KeyName
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.MapIntent
import racing.deadbear.wartui.core.RefreshAge
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsIntent
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.WartuiIntent
import racing.deadbear.wartui.platform.map.StreetsKeeper
import racing.deadbear.wartui.platform.map.TileCache
import racing.deadbear.wartui.platform.permissions.AppPermission
import racing.deadbear.wartui.platform.permissions.Grant
import racing.deadbear.wartui.platform.permissions.LocationPrompter
import racing.deadbear.wartui.platform.permissions.PermissionGate
import racing.deadbear.wartui.platform.permissions.PermissionState
import racing.deadbear.wartui.platform.permissions.SkippedMessages
import racing.deadbear.wartui.platform.permissions.SystemScreens
import racing.deadbear.wartui.platform.prefs.MapCache
import racing.deadbear.wartui.platform.prefs.PhonePrefs
import racing.deadbear.wartui.platform.prefs.PhonePrefsState
import racing.deadbear.wartui.source.ScanThrottle

@OptIn(ExperimentalCoroutinesApi::class)
@ExtendWith(MockitoExtension::class)
class SettingsViewModelTest {
    @Mock private lateinit var core: AppCore

    @Mock private lateinit var prefs: PhonePrefs

    @Mock private lateinit var tiles: TileCache

    @Mock private lateinit var keeper: StreetsKeeper

    @Mock private lateinit var gate: PermissionGate

    @Mock private lateinit var skipped: SkippedMessages

    @Mock private lateinit var throttle: ScanThrottle

    @Mock private lateinit var screens: SystemScreens

    private val dispatcher = StandardTestDispatcher()

    private val models = MutableStateFlow(appModel())

    private val saved = MutableStateFlow<PhonePrefsState?>(PhonePrefsState())

    private val held = MutableStateFlow<Set<AppPermission>>(emptySet())

    /** The prompter the last [viewModel] took, so a test can answer its message. */
    private lateinit var location: LocationPrompter

    @BeforeEach
    fun setUp() {
        Dispatchers.setMain(dispatcher)
    }

    @AfterEach
    fun tearDown() {
        Dispatchers.resetMain()
    }

    private fun TestScope.viewModel(
        model: AppModel = appModel(),
        cellRadio: Boolean = true,
    ): SettingsViewModel {
        models.value = model
        whenever(core.models).thenReturn(models)
        whenever(prefs.state).thenReturn(saved)
        whenever(skipped.skipped).thenReturn(held)
        location = LocationPrompter(gate, skipped)
        return SettingsViewModel(core, prefs, tiles, keeper, location, skipped, throttle, screens, cellRadio)
            .also { advanceUntilIdle() }
    }

    /** The location grant reads [grant]; stubbed only where REFRESH runs, since strict stubs fail an unused one. */
    private fun locationReads(grant: Grant) {
        whenever(gate.state).thenReturn(MutableStateFlow(PermissionState(Grant.Granted, grant, Grant.Granted)))
    }

    private fun sent(intent: SettingsIntent) = verify(core).send(WartuiIntent.Settings(intent))

    private fun notSent(intent: SettingsIntent) = verify(core, never()).send(WartuiIntent.Settings(intent))

    private fun excludedModel(vararg ssids: String) = appModel(settings = settingsModel(excluded = ssids.toList()))

    private val listFault = TextLine("excluded ssids could not be read: start a new list to scan again", Tone.WARNING)

    private val listLock = TextLine("the excluded ssids could not be read: start a new list to change them", Tone.WARNING)

    private val newListAsked =
        Confirm(
            ticket = 7UL,
            line = TextLine("the networks you excluded before will be recorded until you add them again", Tone.WARNING),
        )

    /** The settings while the saved excluded list cannot be read. */
    private fun unreadModel(newExcluded: Confirm? = null) =
        settingsModel(faults = listOf(listFault), excludedLock = listLock, newExcluded = newExcluded)

    private val fan = rowCard(SettingsRow.FAN)

    private val wait = rowCard(SettingsRow.WAIT_FOR_FIX, SettingsGroup.PHONE, RowKind.Switch(true), "on")

    /** One key saved, as the model masks it; the mask is invented. */
    private val wdgwarsSaved = KeysShown(wdgwars = "abc••••••456", wigleName = null, wigleToken = null)

    @Test
    fun `settings view model sends step when phone row is toggled`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(wait))))

            settings.toggle(SettingsRow.WAIT_FOR_FIX)

            // A switch flips on a step of 1, whichever way it stands, and the core saves it at once.
            sent(SettingsIntent.Step(SettingsRow.WAIT_FOR_FIX, 1))
            notSent(SettingsIntent.Apply)
        }

    @Test
    fun `settings view model does not step when phone row is locked`() =
        runTest(dispatcher) {
            val locked =
                rowCard(SettingsRow.REMEMBER_BRIDGE, SettingsGroup.PHONE, RowKind.Switch(true), "on", lock = TextLine("locked", Tone.HINT))
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(locked))))

            settings.toggle(SettingsRow.REMEMBER_BRIDGE)

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model does not step when row is the device's`() =
        runTest(dispatcher) {
            // The device's rows are the device settings page's, where a step is staged.
            val wardriveEsp = rowCard(SettingsRow.WARDRIVE_ESP, kind = RowKind.Switch(true), value = "on")
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(wardriveEsp))))

            settings.toggle(SettingsRow.WARDRIVE_ESP)

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model shows only phone rows when model gives both groups`() =
        runTest(dispatcher) {
            val pool = rowCard(SettingsRow.POOL, value = "US")
            val remember = rowCard(SettingsRow.REMEMBER_BRIDGE, SettingsGroup.PHONE, RowKind.Switch(true), "on")
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(wait, pool, remember, fan))))

            assertEquals(listOf(wait, remember), settings.uiState.value.phoneRows)
        }

    @Test
    fun `settings view model opens way to device settings when device is linked`() =
        runTest(dispatcher) {
            val title = TextLine("device 44:C0", Tone.TEXT)
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(fan), bridgeTitle = title)))

            assertEquals(title, settings.uiState.value.deviceTitle)
            assertTrue(settings.uiState.value.deviceSettingsOpen)
        }

    @Test
    fun `settings view model dims way to device settings when no device is linked`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = settingsModel(rows = listOf(fan))))

            assertNull(settings.uiState.value.deviceTitle)
            assertFalse(settings.uiState.value.deviceSettingsOpen)
        }

    @Test
    fun `settings view model shows masked key when key is saved`() =
        runTest(dispatcher) {
            val settings = viewModel()

            models.value = appModel(settings = settingsModel(keys = wdgwarsSaved))
            advanceUntilIdle()

            assertEquals(wdgwarsSaved, settings.uiState.value.keys)
        }

    @Test
    fun `settings view model sends set key when key is set`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setKey(KeyName.WDGWARS, "invented-wdgwars-key-0000")

            sent(SettingsIntent.SetKey(KeyName.WDGWARS, "invented-wdgwars-key-0000"))
            // The core saves a key the moment it hears of it: nothing waits for APPLY.
            notSent(SettingsIntent.Apply)
        }

    @Test
    fun `settings view model does not send when key text is blank`() =
        runTest(dispatcher) {
            val settings = viewModel()

            // The core reads empty text as a clear, which only CLEAR's yes may send.
            settings.setKey(KeyName.WDGWARS, "")
            settings.setKey(KeyName.WIGLE_TOKEN, "   ")

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model clears key only when clear is confirmed`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = settingsModel(keys = wdgwarsSaved)))

            settings.askClear(KeyName.WDGWARS)
            advanceUntilIdle()

            assertEquals(KeyName.WDGWARS, settings.uiState.value.clearConfirm)
            verify(core, never()).send(any())

            settings.confirmClear()
            advanceUntilIdle()

            sent(SettingsIntent.SetKey(KeyName.WDGWARS, ""))
            assertNull(settings.uiState.value.clearConfirm)
        }

    @Test
    fun `settings view model sends nothing when clear is cancelled`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = settingsModel(keys = wdgwarsSaved)))

            settings.askClear(KeyName.WDGWARS)
            settings.cancelClear()
            advanceUntilIdle()
            // A yes that lands after the no finds no confirmation up.
            settings.confirmClear()

            assertNull(settings.uiState.value.clearConfirm)
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model does not ask to clear when key is not set`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = settingsModel(keys = wdgwarsSaved)))

            settings.askClear(KeyName.WIGLE_TOKEN)
            advanceUntilIdle()
            settings.confirmClear()

            assertNull(settings.uiState.value.clearConfirm)
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model never shows key text when key is set`() =
        runTest(dispatcher) {
            val key = "invented-wigle-token-0000"
            val settings = viewModel()

            settings.setKey(KeyName.WIGLE_TOKEN, key)
            models.value =
                appModel(settings = settingsModel(keys = KeysShown(wdgwars = null, wigleName = null, wigleToken = "inv••••••000")))
            advanceUntilIdle()

            assertFalse(
                settings.uiState.value
                    .toString()
                    .contains(key),
            )
        }

    @Test
    fun `settings view model sends add when add is tapped`() =
        runTest(dispatcher) {
            val settings = viewModel(excludedModel("Example Home", "Example Office"))

            settings.addExcluded("Example Hotspot")

            sent(SettingsIntent.AddExcluded("Example Hotspot"))
        }

    @Test
    fun `settings view model sends removal with ssid when remove is tapped`() =
        runTest(dispatcher) {
            val settings = viewModel(excludedModel("Example Home", "Example Office"))

            settings.removeExcluded("Example Office")

            sent(SettingsIntent.RemoveExcluded("Example Office"))
        }

    @Test
    fun `settings view model sends each removal when remove is tapped twice`() =
        runTest(dispatcher) {
            val settings = viewModel(excludedModel("Example Home", "Example Office", "Example Hotspot"))

            // The core removes by name, so the second finds nothing to remove; a guard here would
            // also block a retry after a removal the core refused as busy.
            settings.removeExcluded("Example Office")
            settings.removeExcluded("Example Office")

            verify(core, times(2)).send(WartuiIntent.Settings(SettingsIntent.RemoveExcluded("Example Office")))
        }

    @Test
    fun `settings view model shows faults and lock when excluded list is unreadable`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = unreadModel()))

            val shown = settings.uiState.value
            assertEquals(listOf(listFault), shown.faults)
            assertEquals(listLock, shown.excludedLock)
            assertNull(shown.newExcludedConfirm)
        }

    @Test
    fun `settings view model shows no fault or lock when settings are read`() =
        runTest(dispatcher) {
            val settings = viewModel(excludedModel("Example Home"))

            val shown = settings.uiState.value
            assertEquals(emptyList<TextLine>(), shown.faults)
            assertNull(shown.excludedLock)
        }

    @Test
    fun `settings view model asks core when new list is started`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = unreadModel()))

            settings.startNewExcluded()

            sent(SettingsIntent.StartNewExcluded)
        }

    @Test
    fun `settings view model sends confirm with ticket when new list is approved`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = unreadModel(newListAsked)))
            assertEquals(newListAsked.line, settings.uiState.value.newExcludedConfirm)

            settings.confirmNewExcluded()

            sent(SettingsIntent.ConfirmNewExcluded(newListAsked.ticket))
        }

    @Test
    fun `settings view model cancels when new list is declined`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(settings = unreadModel(newListAsked)))

            settings.cancelNewExcluded()

            sent(SettingsIntent.CancelNewExcluded)
            notSent(SettingsIntent.ConfirmNewExcluded(newListAsked.ticket))
        }

    @Test
    fun `settings view model saves keep screen on when switch is flipped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setKeepScreenOn(false)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(keepScreenOn = false), change.firstValue(PhonePrefsState()))
            // The phone's own preferences apply at once: nothing is staged in the core.
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model shows no preferences when they are unread`() =
        runTest(dispatcher) {
            saved.value = null
            val settings = viewModel()

            assertNull(settings.uiState.value.prefs)
        }

    @Test
    fun `settings view model shows skipped messages when the store holds one`() =
        runTest(dispatcher) {
            val settings = viewModel()
            assertFalse(settings.uiState.value.skippedMessages)

            held.value = setOf(AppPermission.Notifications)
            advanceUntilIdle()
            assertTrue(settings.uiState.value.skippedMessages)

            held.value = emptySet()
            advanceUntilIdle()
            assertFalse(settings.uiState.value.skippedMessages)
        }

    @Test
    fun `settings view model shows every skipped message again when button is tapped`() =
        runTest(dispatcher) {
            held.value = setOf(AppPermission.Notifications)
            val settings = viewModel()

            settings.showSkippedMessages()

            verify(skipped).showAll()
            // The phone's own: nothing is staged in the core.
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model reads the saved size when the map page opens`() =
        runTest(dispatcher) {
            whenever { tiles.bytes() }.thenReturn(13_002_342L)
            val settings = viewModel()
            assertNull(settings.uiState.value.map.saved)

            settings.openedMap()
            advanceUntilIdle()

            assertEquals(MapPageState(saved = 13_002_342L), settings.uiState.value.map)
            // What the phone holds of the kept streets is read as the page opens, not at start.
            verifyBlocking(keeper) { refreshHeld() }
        }

    @Test
    fun `settings view model clears tiles and reads the size again when clear is tapped`() =
        runTest(dispatcher) {
            whenever { tiles.clear() } doSuspendableAnswer { delay(1_000) }
            whenever { tiles.bytes() }.thenReturn(24_576L)
            val settings = viewModel()

            settings.clearMap()
            runCurrent()
            assertTrue(settings.uiState.value.map.clearing)
            // A second tap while the clear runs starts no second clear.
            settings.clearMap()
            advanceUntilIdle()

            assertEquals(MapPageState(saved = 24_576L, clearing = false), settings.uiState.value.map)
            verifyBlocking(tiles, times(1)) { clear() }
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model cancels a running streets keep before clearing when clear is tapped`() =
        runTest(dispatcher) {
            whenever { tiles.bytes() }.thenReturn(24_576L)
            val keeping = streetsKeepModel(progress = KeepProgress(on = 1_200u, of = 2_475u, line = "1,200 of 2,475 tiles, 18.3 MB"))
            val settings = viewModel(appModel(map = mapModel(streets = keeping)))

            settings.clearMap()
            advanceUntilIdle()

            inOrder(core, tiles) {
                verify(core).send(WartuiIntent.Map(MapIntent.CancelKeepStreets))
                verifyBlocking(tiles) { clear() }
            }
        }

    @Test
    fun `settings view model saves the cache choice when one is picked`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setMapCache(MapCache.Mb200)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(mapCache = MapCache.Mb200), change.firstValue(PhonePrefsState()))
        }

    @Test
    fun `settings view model saves map errors when the switch is flipped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setMapErrors(true)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(mapErrorsLogged = true), change.firstValue(PhonePrefsState()))
        }

    @Test
    fun `settings view model saves the territories switch when it is flipped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setTerritories(true)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(territoriesShown = true), change.firstValue(PhonePrefsState()))
            // The territory sync sends the preference on, not the tab.
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model saves refresh after when it is stepped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setTerritoryRefresh(RefreshAge.SIX_HOURS)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(territoryRefresh = RefreshAge.SIX_HOURS), change.firstValue(PhonePrefsState()))
        }

    @Test
    fun `settings view model sends cancel when a territory fetch runs`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(map = mapModel(territory = territoryModel(TerritoryState.FETCHING))))

            settings.cancelTerritoryFetch()

            verify(core).send(WartuiIntent.Map(MapIntent.CancelTerritories))
        }

    @Test
    fun `settings view model sends no cancel when no territory fetch runs`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(map = mapModel(territory = territoryModel(TerritoryState.READY))))

            settings.cancelTerritoryFetch()

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model shows the model territory when it changes`() =
        runTest(dispatcher) {
            val settings = viewModel()
            val needsKey = territoryModel(TerritoryState.NEEDS_KEY, line = TextLine("a WDGWars key is needed", Tone.WARNING))

            models.value = appModel(map = mapModel(territory = needsKey))
            advanceUntilIdle()

            assertEquals(needsKey, settings.uiState.value.territory)
        }

    @ParameterizedTest
    @EnumSource(KeepRadius::class)
    fun `settings view model sends keep offline with the saved radius when refresh is tapped`(radius: KeepRadius) =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(territoriesShown = true, keepRadius = radius)
            locationReads(Grant.Granted)
            val settings = viewModel()

            settings.refreshKept()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.KeepOffline(radius)))
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `settings view model asks for location when refresh is tapped and location was never asked`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            whenever { gate.request(AppPermission.Location) }.thenReturn(Grant.Granted)
            val settings = viewModel()

            settings.refreshKept()
            advanceUntilIdle()
            location.proceed()
            advanceUntilIdle()

            verifyBlocking(gate) { request(AppPermission.Location) }
            verify(core).send(WartuiIntent.Map(MapIntent.KeepOffline(KeepRadius.SMALL)))
        }

    @Test
    fun `settings view model sends keep offline and says why location is asked when refresh is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            val settings = viewModel()

            settings.refreshKept()
            advanceUntilIdle()

            // The keep goes before any answer.
            verify(core).send(WartuiIntent.Map(MapIntent.KeepOffline(KeepRadius.SMALL)))
            assertTrue(location.explaining.value)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `settings view model sends keep offline and asks no location when operator answers no thanks`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            val settings = viewModel()

            settings.refreshKept()
            advanceUntilIdle()
            location.noThanks()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.KeepOffline(KeepRadius.SMALL)))
            verify(skipped).skip(AppPermission.Location)
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `settings view model sends keep offline without asking when location is refused`() =
        runTest(dispatcher) {
            locationReads(Grant.DeniedForGood)
            val settings = viewModel()

            settings.refreshKept()
            advanceUntilIdle()

            verifyBlocking(gate, never()) { request(any()) }
            verify(core).send(WartuiIntent.Map(MapIntent.KeepOffline(KeepRadius.SMALL)))
        }

    @Test
    fun `settings view model sends keep shown when save for offline shows and leaves`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.keepShown()
            settings.keepHidden()

            val intents = argumentCaptor<WartuiIntent>()
            verify(core, times(2)).send(intents.capture())
            assertEquals(
                listOf(WartuiIntent.Map(MapIntent.KeepShown(true)), WartuiIntent.Map(MapIntent.KeepShown(false))),
                intents.allValues,
            )
        }

    @Test
    fun `settings view model sends no keep when refresh is tapped before preferences are read`() =
        runTest(dispatcher) {
            saved.value = null
            val settings = viewModel()

            settings.refreshKept()

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model saves the keep radius when one is picked`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setKeepRadius(KeepRadius.LARGE)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(keepRadius = KeepRadius.LARGE), change.firstValue(PhonePrefsState()))
            // The radius rides REFRESH's intent: picking one sends nothing.
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model sends cancel keep when a keep runs`() =
        runTest(dispatcher) {
            val keeping = territoryModel(TerritoryState.READY, keepProgress = KeepProgress(on = 2u, of = 5u, line = "2 of 5"))
            val settings = viewModel(appModel(map = mapModel(territory = keeping)))

            settings.cancelKeep()

            verify(core).send(WartuiIntent.Map(MapIntent.CancelKeepOffline))
        }

    @Test
    fun `settings view model sends no cancel keep when no keep runs`() =
        runTest(dispatcher) {
            val settings = viewModel(appModel(map = mapModel(territory = territoryModel(TerritoryState.FETCHING))))

            settings.cancelKeep()

            verify(core, never()).send(any())
        }

    @ParameterizedTest
    @EnumSource(KeepRadius::class)
    fun `settings view model sends keep streets with the saved radius when streets refresh is tapped`(radius: KeepRadius) =
        runTest(dispatcher) {
            // The territories' radius is another preference, which the streets keep never reads.
            saved.value = PhonePrefsState(keepRadius = KeepRadius.LARGE, streetsKeepRadius = radius)
            locationReads(Grant.Granted)
            val settings = viewModel()

            settings.refreshKeptStreets()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.KeepStreets(radius)))
            verifyBlocking(gate, never()) { request(any()) }
        }

    @Test
    fun `settings view model sends keep streets and says why location is asked when streets refresh is tapped`() =
        runTest(dispatcher) {
            locationReads(Grant.NotAsked)
            val settings = viewModel()

            settings.refreshKeptStreets()
            advanceUntilIdle()

            verify(core).send(WartuiIntent.Map(MapIntent.KeepStreets(KeepRadius.SMALL)))
            assertTrue(location.explaining.value)
        }

    @Test
    fun `settings view model sends no keep streets when streets refresh is tapped before preferences are read`() =
        runTest(dispatcher) {
            saved.value = null
            val settings = viewModel()

            settings.refreshKeptStreets()

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model saves the streets keep radius when one is picked`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setStreetsKeepRadius(KeepRadius.MEDIUM)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(streetsKeepRadius = KeepRadius.MEDIUM), change.firstValue(PhonePrefsState()))
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model sends cancel keep streets when a streets keep runs`() =
        runTest(dispatcher) {
            val keeping = streetsKeepModel(progress = KeepProgress(on = 0u, of = 0u, line = "starting"))
            val settings = viewModel(appModel(map = mapModel(streets = keeping)))

            settings.cancelKeepStreets()

            verify(core).send(WartuiIntent.Map(MapIntent.CancelKeepStreets))
        }

    @Test
    fun `settings view model sends no cancel keep streets when no streets keep runs`() =
        runTest(dispatcher) {
            // A territories keep running is not the streets'.
            val territory = territoryModel(TerritoryState.READY, keepProgress = KeepProgress(on = 2u, of = 5u, line = "2 of 5"))
            val settings = viewModel(appModel(map = mapModel(territory = territory)))

            settings.cancelKeepStreets()

            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model sends streets keep shown when the streets keep shows and leaves`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.streetsKeepShown()
            settings.streetsKeepHidden()

            val intents = argumentCaptor<WartuiIntent>()
            verify(core, times(2)).send(intents.capture())
            assertEquals(
                listOf(WartuiIntent.Map(MapIntent.StreetsKeepShown(true)), WartuiIntent.Map(MapIntent.StreetsKeepShown(false))),
                intents.allValues,
            )
        }

    @Test
    fun `settings view model shows the streets keep as the model gives it`() =
        runTest(dispatcher) {
            val told = streetsKeepModel(told = TextLine("keeping the streets for offline use was canceled", Tone.HINT))
            val settings = viewModel()

            models.value = appModel(map = mapModel(streets = told))
            advanceUntilIdle()

            assertEquals(told, settings.uiState.value.streets)
        }

    /** A kept area as the core words it; the line names no place. */
    private val area = StreetsArea(9u, TextLine("saved 3 days ago, 80 km, 2,475 tiles to zoom 13, 31.2 MB, 190 km away", Tone.HINT))

    @Test
    fun `settings view model asks to confirm and removes nothing when an area remove is tapped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.askRemove(area)
            advanceUntilIdle()

            assertEquals(area, settings.uiState.value.map.removeConfirm)
            verifyBlocking(keeper, never()) { remove(any()) }
        }

    @Test
    fun `settings view model removes the area by its region id when the removal is confirmed`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.askRemove(area)
            settings.confirmRemove()
            advanceUntilIdle()

            verifyBlocking(keeper) { remove(9L) }
            assertNull(settings.uiState.value.map.removeConfirm)
        }

    @Test
    fun `settings view model sends no streets refresh and asks no removal while a removal runs`() =
        runTest(dispatcher) {
            whenever { keeper.remove(9L) } doSuspendableAnswer { delay(1_000) }
            val settings = viewModel()
            settings.askRemove(area)
            settings.confirmRemove()
            runCurrent()
            assertTrue(settings.uiState.value.map.removing)

            // The core would place this keep against the areas before the removal.
            settings.refreshKeptStreets()
            settings.askRemove(area)
            settings.confirmRemove()
            runCurrent()

            verify(core, never()).send(any())
            assertNull(settings.uiState.value.map.removeConfirm)
            advanceUntilIdle()
            assertFalse(settings.uiState.value.map.removing)
            verifyBlocking(keeper, times(1)) { remove(any()) }
        }

    @Test
    fun `settings view model sends keep streets after the removal when streets refresh is tapped once it ends`() =
        runTest(dispatcher) {
            locationReads(Grant.Granted)
            val settings = viewModel()
            settings.askRemove(area)
            settings.confirmRemove()
            advanceUntilIdle()
            assertFalse(settings.uiState.value.map.removing)

            settings.refreshKeptStreets()
            advanceUntilIdle()

            // The removal told the core what is left before it returned, so the keep is placed against that.
            inOrder(keeper, core) {
                verifyBlocking(keeper) { remove(9L) }
                verify(core).send(WartuiIntent.Map(MapIntent.KeepStreets(KeepRadius.SMALL)))
            }
        }

    @Test
    fun `settings view model removes nothing when the removal is dismissed`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.askRemove(area)
            settings.cancelRemove()
            advanceUntilIdle()
            // A yes that lands after the no finds no confirmation up.
            settings.confirmRemove()
            advanceUntilIdle()

            assertNull(settings.uiState.value.map.removeConfirm)
            verifyBlocking(keeper, never()) { remove(any()) }
        }

    @Test
    fun `settings view model asks no removal when a streets keep runs`() =
        runTest(dispatcher) {
            val keeping = streetsKeepModel(progress = KeepProgress(on = 0u, of = 0u, line = "starting"), areas = listOf(area))
            val settings = viewModel(appModel(map = mapModel(streets = keeping)))

            settings.askRemove(area)
            advanceUntilIdle()

            assertNull(settings.uiState.value.map.removeConfirm)
        }

    @Test
    fun `settings view model removes nothing when a streets keep starts while the removal is up`() =
        runTest(dispatcher) {
            val settings = viewModel()
            settings.askRemove(area)
            advanceUntilIdle()

            models.value = appModel(map = mapModel(streets = streetsKeepModel(progress = KeepProgress(0u, 0u, "starting"))))
            settings.confirmRemove()
            advanceUntilIdle()

            assertNull(settings.uiState.value.map.removeConfirm)
            verifyBlocking(keeper, never()) { remove(any()) }
        }

    @Test
    fun `settings view model saves phone wifi when the switch is flipped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setPhoneWifi(true)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(phoneWifi = true), change.firstValue(PhonePrefsState()))
            // The core hears of it from the app's own sync, not from the tab.
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model saves phone bluetooth and shows no sheet when the switch is flipped`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            val settings = viewModel()

            settings.setPhoneBluetooth(true)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(phoneBluetooth = true), change.firstValue(PhonePrefsState()))
            // The core hears of it from the app's own sync. Android's throttle is on Wi-Fi alone.
            verify(core, never()).send(any())
            assertNull(settings.uiState.value.throttleSheet)
        }

    @Test
    fun `settings view model saves phone cell when the switch is flipped`() =
        runTest(dispatcher) {
            val settings = viewModel()

            settings.setPhoneCell(false)
            advanceUntilIdle()

            val change = argumentCaptor<(PhonePrefsState) -> PhonePrefsState>()
            verifyBlocking(prefs) { update(change.capture()) }
            assertEquals(PhonePrefsState(phoneCell = false), change.firstValue(PhonePrefsState()))
            verify(core, never()).send(any())
        }

    @Test
    fun `settings view model shows phone cell when phone has a cellular radio`() =
        runTest(dispatcher) {
            assertTrue(viewModel(cellRadio = true).uiState.value.cellRadio)
        }

    @Test
    fun `settings view model hides phone cell when phone has no cellular radio`() =
        runTest(dispatcher) {
            assertFalse(viewModel(cellRadio = false).uiState.value.cellRadio)
        }

    @Test
    fun `settings view model offers developer options when phone wifi turns on while throttled`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            whenever(throttle.developerOptionsOn()).thenReturn(true)
            val settings = viewModel()

            settings.setPhoneWifi(true)
            advanceUntilIdle()

            assertEquals(ThrottleScreen.DeveloperOptions, settings.uiState.value.throttleSheet)
        }

    @Test
    fun `settings view model offers about phone when phone wifi turns on while developer options are hidden`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            whenever(throttle.developerOptionsOn()).thenReturn(false)
            val settings = viewModel()

            settings.setPhoneWifi(true)
            advanceUntilIdle()

            assertEquals(ThrottleScreen.AboutPhone, settings.uiState.value.throttleSheet)
        }

    @Test
    fun `settings view model shows no throttle sheet when phone wifi turns on unthrottled`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(false)
            val settings = viewModel()

            settings.setPhoneWifi(true)
            advanceUntilIdle()

            assertNull(settings.uiState.value.throttleSheet)
            verify(throttle, never()).developerOptionsOn()
        }

    @Test
    fun `settings view model shows no throttle sheet when phone wifi turns off`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            val settings = viewModel()

            settings.setPhoneWifi(false)
            advanceUntilIdle()

            assertNull(settings.uiState.value.throttleSheet)
        }

    @ParameterizedTest
    @EnumSource(ThrottleScreen::class)
    fun `settings view model opens the sheet's screen and closes it when its button is tapped`(screen: ThrottleScreen) =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            whenever(throttle.developerOptionsOn()).thenReturn(screen == ThrottleScreen.DeveloperOptions)
            val settings = viewModel()
            settings.setPhoneWifi(true)
            advanceUntilIdle()

            settings.openThrottleScreen()
            advanceUntilIdle()

            when (screen) {
                ThrottleScreen.DeveloperOptions -> verify(screens).developerOptions()
                ThrottleScreen.AboutPhone -> verify(screens).aboutPhone()
            }
            assertNull(settings.uiState.value.throttleSheet)
        }

    @Test
    fun `settings view model closes throttle sheet and opens nothing when not now is tapped`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            whenever(throttle.developerOptionsOn()).thenReturn(true)
            val settings = viewModel()
            settings.setPhoneWifi(true)
            advanceUntilIdle()

            settings.closeThrottleSheet()
            advanceUntilIdle()

            assertNull(settings.uiState.value.throttleSheet)
            verify(screens, never()).developerOptions()
            verify(screens, never()).aboutPhone()
        }

    @Test
    fun `settings view model clears throttle note when throttling is off on resume`() =
        runTest(dispatcher) {
            saved.value = PhonePrefsState(phoneWifi = true)
            whenever(throttle.throttled()).thenReturn(true, false)
            val settings = viewModel()
            assertTrue(settings.uiState.value.throttleNote)

            // Back from Developer options, with throttling turned off there.
            settings.onResume()
            advanceUntilIdle()

            assertFalse(settings.uiState.value.throttleNote)
        }

    @Test
    fun `settings view model shows no throttle note when phone wifi is off`() =
        runTest(dispatcher) {
            whenever(throttle.throttled()).thenReturn(true)
            val settings = viewModel()

            assertFalse(settings.uiState.value.throttleNote)
        }
}
