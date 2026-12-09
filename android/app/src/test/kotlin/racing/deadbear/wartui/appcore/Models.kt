package racing.deadbear.wartui.appcore

import racing.deadbear.wartui.core.AppModel
import racing.deadbear.wartui.core.AppModelNumbered
import racing.deadbear.wartui.core.CapturesModel
import racing.deadbear.wartui.core.ConnectModel
import racing.deadbear.wartui.core.DeviceModel
import racing.deadbear.wartui.core.Distance
import racing.deadbear.wartui.core.KeyState
import racing.deadbear.wartui.core.KeysShown
import racing.deadbear.wartui.core.LinkModel
import racing.deadbear.wartui.core.MapModel
import racing.deadbear.wartui.core.ScanModel
import racing.deadbear.wartui.core.SettingsModel
import racing.deadbear.wartui.core.Stage
import racing.deadbear.wartui.core.Temperature
import racing.deadbear.wartui.core.TextLine
import racing.deadbear.wartui.core.Tone
import racing.deadbear.wartui.core.TrailState
import racing.deadbear.wartui.core.Units
import racing.deadbear.wartui.core.Wants

/**
 * Test data: an app core's model with nothing open, which a test changes only where its case
 * needs. It builds values, and stands in for no object.
 */
fun appModel(
    stage: Stage = Stage.NO_BRIDGE,
    link: LinkModel = LinkModel(kind = null, up = false, line = TextLine("no device", Tone.HINT)),
    notice: TextLine? = null,
    scan: ScanModel = scanModel(),
): AppModel =
    AppModel(
        stage = stage,
        wants = Wants(location = false, keepAlive = false),
        link = link,
        notice = notice,
        device =
            DeviceModel(
                connect =
                    ConnectModel(
                        searching = false,
                        searched = false,
                        nearby = emptyList(),
                        progress = emptyList(),
                        problem = null,
                        retryInS = null,
                    ),
                bridge = null,
                slots = 0u,
                nodes = emptyList(),
                nodesLine = TextLine("no nodes", Tone.HINT),
                receiver = null,
                faults = emptyList(),
                notes = emptyList(),
                disconnectConfirm = null,
            ),
        scan = scan,
        map =
            MapModel(
                epoch = 0u,
                capture = null,
                title = null,
                pinned = false,
                here = null,
                totalAps = 0UL,
                legend = emptyList(),
                state = TrailState.Loading,
            ),
        captures = CapturesModel(loaded = false, rows = emptyList(), error = null, job = null),
        settings =
            SettingsModel(
                rows = emptyList(),
                bridgeTitle = null,
                keys = KeysShown(KeyState.NOT_SET, KeyState.NOT_SET, KeyState.NOT_SET),
                excluded = emptyList(),
                excludedRefusal = null,
                dirty = false,
                sd = null,
                canFormatSd = false,
                sdFormat = null,
                units = Units(Distance.METERS, Temperature.CELSIUS),
            ),
    )

/** The Scan tab's model with no device, which a test changes where its case needs. */
fun scanModel(): ScanModel =
    ScanModel(
        headline = TextLine("no device", Tone.HINT),
        position = TextLine("pos none", Tone.HINT),
        elapsedS = null,
        uniqueWifi = 0UL,
        uniqueBluetooth = 0UL,
        wifiSightings = 0UL,
        bluetoothSightings = 0UL,
        chart = emptyList(),
        nodesOk = 0u,
        nodesTotal = 0u,
        nodesLine = TextLine("0 of 0 ok", Tone.TEXT),
        faults = emptyList(),
        notes = emptyList(),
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
