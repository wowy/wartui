package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.Allowed
import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.AppModelNumbered
import racing.deadbear.wartui.core.BridgeCard
import racing.deadbear.wartui.core.CaptureCard
import racing.deadbear.wartui.core.CapturesModel
import racing.deadbear.wartui.core.Confirm
import racing.deadbear.wartui.core.ConnectModel
import racing.deadbear.wartui.core.DeviceModel
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.GridStep
import racing.deadbear.wartui.core.Heat
import racing.deadbear.wartui.core.HeatStep
import racing.deadbear.wartui.core.Here
import racing.deadbear.wartui.core.JobModel
import racing.deadbear.wartui.core.KeepChoice
import racing.deadbear.wartui.core.KeepProgress
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.LinkOver
import racing.deadbear.wartui.core.MapModel
import racing.deadbear.wartui.core.NearbyBridge
import racing.deadbear.wartui.core.NodeCard
import racing.deadbear.wartui.core.NodeUpdate
import racing.deadbear.wartui.core.Notice
import racing.deadbear.wartui.core.PairingShown
import racing.deadbear.wartui.core.Problem
import racing.deadbear.wartui.core.ReceiverCard
import racing.deadbear.wartui.core.Remedy
import racing.deadbear.wartui.core.RowCard
import racing.deadbear.wartui.core.RowKind
import racing.deadbear.wartui.core.ScanModel
import racing.deadbear.wartui.core.SelectedCell
import racing.deadbear.wartui.core.SettingsGroup
import racing.deadbear.wartui.core.SettingsModel
import racing.deadbear.wartui.core.SettingsRow
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.StoredTile
import racing.deadbear.wartui.core.StreetsArea
import racing.deadbear.wartui.core.StreetsChoice
import racing.deadbear.wartui.core.StreetsKeepModel
import racing.deadbear.wartui.core.StreetsOrder
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.TerritoryBand
import racing.deadbear.wartui.core.TerritoryModel
import racing.deadbear.wartui.core.TerritoryState
import racing.deadbear.wartui.core.TerritoryView
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.TrailDelta
import racing.deadbear.wartui.core.TrailPoint
import racing.deadbear.wartui.core.TrailSegment
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.core.Units
import racing.deadbear.wartui.core.UpdateModel
import racing.deadbear.wartui.core.UpdateOffer
import racing.deadbear.wartui.core.UpdateOutcome
import racing.deadbear.wartui.core.UpdateRunning
import racing.deadbear.wartui.core.Wants
import racing.deadbear.wartui.core.WifiBandTotals

/**
 * Test data: an app core's model with nothing open, which a test changes only where its case
 * needs. It builds values, and stands in for no object.
 */
fun appModel(
    stage: Stage = Stage.NO_BRIDGE,
    link: LinkModel = LinkModel(kind = null, up = false, line = TextLine("no device", Tone.HINT)),
    notice: Notice? = null,
    scan: ScanModel = scanModel(),
    device: DeviceModel = deviceModel(),
    settings: SettingsModel = settingsModel(),
    captures: CapturesModel = capturesModel(loaded = false),
    map: MapModel = mapModel(epoch = 0u, state = TrailState.Loading),
): AppModel =
    AppModel(
        stage = stage,
        wants = Wants(location = false, keepAlive = false),
        link = link,
        notice = notice,
        device = device,
        scan = scan,
        map = map,
        captures = captures,
        settings = settings,
    )

/** The Captures tab's model, read, with no capture and no job, which a test changes where its case needs. */
fun capturesModel(
    loaded: Boolean = true,
    rows: List<CaptureCard> = emptyList(),
    error: TextLine? = null,
    job: JobModel? = null,
): CapturesModel = CapturesModel(loaded = loaded, rows = rows, error = error, job = job)

/** A capture with every action open, never uploaded nor exported. */
fun captureCard(
    capture: String,
    started: String = "2026-12-06 09:14",
    running: Boolean = false,
    testData: Boolean = false,
    exports: List<String> = emptyList(),
    can: Allowed = allowed(),
): CaptureCard =
    CaptureCard(
        capture = capture,
        started = TextLine(started, Tone.TEXT),
        size = TextLine("41 MB", Tone.HINT),
        running = running,
        testData = testData,
        unreadable = false,
        wdgwars = TextLine("never", Tone.HINT),
        wigle = TextLine("never", Tone.HINT),
        exports = exports,
        can = can,
    )

/** A card's actions, each open unless a test gives its lock. */
fun allowed(
    map: TextLine? = null,
    upload: TextLine? = null,
    export: TextLine? = null,
    shareDatabase: TextLine? = null,
    shareExport: TextLine? = null,
    delete: TextLine? = null,
    deleteExport: TextLine? = null,
): Allowed = Allowed(map, upload, export, shareDatabase, shareExport, delete, deleteExport)

/** The Settings tab's model with nothing staged, which a test changes where its case needs. */
fun settingsModel(
    rows: List<RowCard> = emptyList(),
    bridgeTitle: TextLine? = null,
    keys: KeysShown = KeysShown(wdgwars = null, wigleName = null, wigleToken = null),
    excluded: List<String> = emptyList(),
    excludedRefusal: TextLine? = null,
    dirty: Boolean = false,
    sd: TextLine? = null,
    canFormatSd: Boolean = false,
    sdFormat: Confirm? = null,
): SettingsModel =
    SettingsModel(
        rows = rows,
        bridgeTitle = bridgeTitle,
        keys = keys,
        excluded = excluded,
        excludedRefusal = excludedRefusal,
        dirty = dirty,
        sd = sd,
        canFormatSd = canFormatSd,
        sdFormat = sdFormat,
        units = Units(Distance.METERS, Temperature.CELSIUS),
    )

/** A device's stepper [row], unlocked, able to move both ways. */
fun rowCard(
    row: SettingsRow,
    group: SettingsGroup = SettingsGroup.BRIDGE,
    kind: RowKind = RowKind.Stepper,
    value: String = "40%",
    lock: TextLine? = null,
    canStepDown: Boolean = true,
    canStepUp: Boolean = true,
): RowCard =
    RowCard(
        row = row,
        group = group,
        kind = kind,
        value = TextLine(value, Tone.TEXT),
        lock = lock,
        canStepDown = canStepDown,
        canStepUp = canStepUp,
        note = null,
    )

/** The Device tab's model with no device, which a test changes where its case needs. */
fun deviceModel(
    connect: ConnectModel = connectModel(),
    bridge: BridgeCard? = null,
    slots: UByte = 0u,
    nodes: List<NodeCard> = emptyList(),
    receiver: ReceiverCard? = null,
    disconnectConfirm: TextLine? = null,
    update: UpdateModel = UpdateModel(offer = null, running = null, outcome = null),
): DeviceModel =
    DeviceModel(
        connect = connect,
        bridge = bridge,
        slots = slots,
        nodes = nodes,
        nodesLine = TextLine("no nodes", Tone.HINT),
        receiver = receiver,
        faults = emptyList(),
        notes = emptyList(),
        disconnectConfirm = disconnectConfirm,
        update = update,
    )

/** What UPDATE offers: the device and the nodes behind, unlocked unless a test gives its [lock]. */
fun updateOffer(lock: TextLine? = null): UpdateOffer =
    UpdateOffer(
        lines = listOf(TextLine("device 0.6.0 -> 0.7.0", Tone.TEXT), TextLine("13 nodes 0.1.0 -> 0.2.0", Tone.TEXT)),
        warning = TextLine("each node stops scanning and restarts into the new firmware", Tone.WARNING),
        lock = lock,
    )

/** An update sending the nodes their firmware, STOP open unless a test gives its [stopLock]. */
fun updateRunning(
    stopLock: TextLine? = null,
    step: TextLine = TextLine("updating 13 nodes", Tone.HINT),
    noticeLine: String? = "0 of 13 done, 41%",
): UpdateRunning =
    UpdateRunning(
        step = step,
        nodes = listOf(NodeUpdate(label = "N1", line = TextLine("0.1.0 -> 0.2.0  41%", Tone.TEXT), percent = 41u)),
        stopLock = stopLock,
        device = null,
        noticeLine = noticeLine,
    )

/** An update that ended with one node failed. */
fun updateOutcome(): UpdateOutcome =
    UpdateOutcome(
        line = TextLine("1 of 13 nodes failed to update", Tone.FAULT),
        failed = listOf(TextLine("N9  failed: no answer", Tone.FAULT)),
        warnings = emptyList(),
        device = null,
    )

/** Finding a device before any survey, which a test changes where its case needs. */
fun connectModel(
    nearby: List<NearbyBridge> = emptyList(),
    problem: Problem? = null,
    retryInS: UInt? = null,
    searching: Boolean = false,
): ConnectModel =
    ConnectModel(
        searching = searching,
        searched = nearby.isNotEmpty(),
        nearby = nearby,
        progress = emptyList(),
        problem = problem,
        retryInS = retryInS,
    )

/** A problem with [remedy], connecting to [bridge] when it names one. One over USB names none. */
fun problem(
    remedy: Remedy,
    bridge: String? = null,
    over: LinkOver? = bridge?.let { LinkOver.BLUETOOTH },
): Problem =
    Problem(
        line = TextLine("the device refused this phone", Tone.FAULT),
        detail = emptyList(),
        remedy = remedy,
        bridge = bridge,
        over = over,
    )

/** FORGET ALL PAIRINGS' confirm over Bluetooth, as sample text: the question, then what follows. */
val forgetConfirmOverBluetooth: List<TextLine> =
    listOf(
        TextLine("forget every pairing?", Tone.TEXT),
        TextLine("this phone's link will end", Tone.WARNING),
        TextLine("every other phone and computer must do the same", Tone.WARNING),
    )

/** A device's card, its link up, its pairing closed and FORGET ALL PAIRINGS unlocked. */
fun bridgeCard(
    pairing: PairingShown = PairingShown.Closed,
    pairingLock: TextLine? = null,
    pairingOffered: Boolean = true,
    forgetLock: TextLine? = null,
    forgetConfirm: List<TextLine> = forgetConfirmOverBluetooth,
): BridgeCard =
    BridgeCard(
        name = TextLine("device 44:C0", Tone.TEXT),
        link = TextLine("bluetooth, MTU 182", Tone.OK),
        firmware = TextLine("firmware 0.7.0", Tone.TEXT),
        uptime = TextLine("up 2 h 14 min", Tone.TEXT),
        temperature = null,
        fan = null,
        sd = null,
        bonds = 1u,
        bondsMax = 4u,
        pairing = pairing,
        pairingLock = pairingLock,
        pairingOffered = pairingOffered,
        forgetLock = forgetLock,
        forgetConfirm = forgetConfirm,
    )

/** An alive node in [slot], placed at the same [tile]. */
fun nodeCard(
    slot: UByte,
    tile: UByte = slot,
    sightings: ULong = 0UL,
    powerCycleLock: TextLine? = null,
): NodeCard =
    NodeCard(
        slot = slot,
        tile = tile,
        label = "N${tile.toInt() + 1}",
        status = TextLine("alive", Tone.OK),
        tail = "57:84",
        firmware = TextLine("v0.1.0", Tone.TEXT),
        share = TextLine("channels 36,40,44", Tone.TEXT),
        sightings = sightings,
        batchesLost = 0UL,
        temperature = null,
        supply = null,
        powerCycleLock = powerCycleLock,
    )

/** The device's receiver with a fix. */
fun receiverCard(): ReceiverCard = ReceiverCard(status = TextLine("3D fix", Tone.OK), solution = emptyList(), sky = emptyList())

/** The Scan tab's model with no device, which a test changes where its case needs. */
fun scanModel(): ScanModel =
    ScanModel(
        headline = TextLine("no device", Tone.HINT),
        position = TextLine("pos none", Tone.HINT),
        noticePosition = "pos none",
        scansBluetooth = false,
        elapsedS = null,
        uniqueWifi = 0UL,
        uniqueWifiByBand = WifiBandTotals(ghz24 = 0UL, ghz5 = 0UL, ghz6 = 0UL),
        uniqueBluetooth = 0UL,
        wifiSightings = 0UL,
        bluetoothSightings = 0UL,
        chart = emptyList(),
        nodesOk = 0u,
        nodesTotal = 0u,
        nodesLine = TextLine("0 of 0 ok", Tone.TEXT),
        faults = emptyList(),
        notes = emptyList(),
        sources = emptyList(),
        fixWait = null,
        summary = null,
        canStart = TextLine("no device", Tone.WARNING),
        locationRemedy = null,
    )

/** [value] numbered [seq]. */
fun numbered(
    seq: ULong,
    value: AppModel = appModel(),
): AppModelNumbered = AppModelNumbered(seq, value)

/** The Map tab's model of trail [epoch], which a test changes where its case needs. */
fun mapModel(
    epoch: UInt = 1u,
    state: TrailState = TrailState.Live,
    title: TextLine? = TextLine("running", Tone.TEXT),
    here: Here? = null,
    totalAps: ULong = 0UL,
    pinned: Boolean = false,
    defaultLive: Boolean = false,
    territory: TerritoryModel = territoryModel(),
    streets: StreetsKeepModel = streetsKeepModel(),
): MapModel =
    MapModel(
        epoch = epoch,
        capture = null,
        title = title,
        pinned = pinned,
        defaultLive = defaultLive,
        here = here,
        totalAps = totalAps,
        legend = Heat.entries.map { HeatStep(it, it.name) },
        state = state,
        territory = territory,
        streets = streets,
    )

/** The streets' keep for offline with no keep running, told or held, which a test changes where its case needs. */
fun streetsKeepModel(
    radii: List<StreetsChoice> = emptyList(),
    progress: KeepProgress? = null,
    told: TextLine? = null,
    total: TextLine? = null,
    areas: List<StreetsArea> = emptyList(),
    next: TextLine? = null,
    order: StreetsOrder? = null,
): StreetsKeepModel =
    StreetsKeepModel(radii = radii, progress = progress, told = told, total = total, areas = areas, next = next, order = order)

/** The map's territory overlay in [state], with no line, age or keep, which a test changes where its case needs. */
fun territoryModel(
    state: TerritoryState = TerritoryState.OFF,
    age: TextLine? = null,
    line: TextLine? = null,
    told: TextLine? = null,
    revision: ULong = 0UL,
    drawZoom: Double = 6.0,
    mergeZoom: Double = 6.0,
    tapZoom: Double = 6.0,
    selected: SelectedCell? = null,
    keepRadii: List<KeepChoice> = emptyList(),
    keepProgress: KeepProgress? = null,
    keepTold: TextLine? = null,
    stored: TextLine? = null,
): TerritoryModel =
    TerritoryModel(
        state = state,
        age = age,
        drawZoom = drawZoom,
        mergeZoom = mergeZoom,
        tapZoom = tapZoom,
        revision = revision,
        line = line,
        told = told,
        selected = selected,
        keepRadii = keepRadii,
        keepProgress = keepProgress,
        keepTold = keepTold,
        stored = stored,
    )

/**
 * A read of the view in [band] at [revision], its cells' text as the core writes it: one quarter
 * degree cell at 0.5° N 0.5° E for each of [colors], each `#rrggbb`. It holds as many runs and
 * cells as colors, over one stored tile.
 */
fun territoryView(
    vararg colors: String,
    revision: ULong = 0UL,
    band: TerritoryBand = TerritoryBand.CELLS,
): TerritoryView =
    TerritoryView(
        revision = revision,
        band = band,
        step = GridStep(0.25, 0.25),
        geojson = territoryText(*colors),
        runs = colors.size.toUInt(),
        cells = colors.size.toULong(),
        tiles = listOf(StoredTile(0, 0, 0L)),
    )

/** A FeatureCollection as the core writes one, a quarter degree cell at 0.5° N 0.5° E for each of [colors]. */
fun territoryText(vararg colors: String): String =
    colors.joinToString(separator = ",", prefix = """{"type":"FeatureCollection","features":[""", postfix = "]}") { color ->
        """{"type":"Feature","geometry":{"type":"Polygon","coordinates":[[[0.5,0.5],[0.75,0.5],[0.75,0.75],[0.5,0.75],[0.5,0.5]]]},""" +
            """"properties":{"color":"$color"}}"""
    }

/** A segment numbered [seq] through [points], each a latitude and longitude pair. */
fun trailSegment(
    seq: UInt,
    vararg points: Pair<Double, Double>,
    heat: Heat = Heat.FEW,
): TrailSegment =
    TrailSegment(
        seq = seq,
        points = points.map { (lat, lon) -> TrailPoint(lat, lon) },
        heardAps = 3u,
        heat = heat,
        startedMs = 0L,
        endedMs = 0L,
        joinsPrevious = seq > 1u,
    )

/** A trail delta for [epoch] at [rev]. */
fun trailDelta(
    epoch: UInt = 1u,
    rev: ULong = 1UL,
    reset: Boolean = true,
    closed: List<TrailSegment> = emptyList(),
    open: TrailSegment? = null,
): TrailDelta = TrailDelta(epoch = epoch, rev = rev, reset = reset, closed = closed, open = open)
