#if DEBUG
  import WartuiCore

  /// Whole models for the fixtures, the previews and the tests, worded as the core words them.
  nonisolated enum SampleModel {
    /// Nothing connected and no capture stored.
    static let noDevice = AppModel(
      stage: .noBridge,
      wants: Wants(location: false, keepAlive: false),
      link: LinkModel(kind: nil, up: false, line: hint("no device")),
      notice: nil,
      device: DeviceModel(
        connect: ConnectModel(
          searching: false, searched: false, nearby: [], progress: [], problem: nil, retryInS: nil,
          findHint: hint("if your device isn't listed, power-cycle it")),
        bridge: nil, slots: 0, nodes: [], nodesLine: hint("no nodes"), receiver: nil, faults: [],
        notes: [], disconnectConfirm: nil,
        update: UpdateModel(offer: nil, running: nil, outcome: nil)),
      scan: ScanModel(
        headline: hint("no device"),
        position: hint("pos none"),
        noticePosition: "pos none", scansBluetooth: false, elapsedS: nil, uniqueWifi: 0,
        uniqueWifiByBand: WifiBandTotals(ghz24: 0, ghz5: 0, ghz6: 0), uniqueBluetooth: 0,
        wifiSightings: 0, bluetoothSightings: 0, chart: [], nodesOk: 0, nodesTotal: 0,
        nodesLine: nil, noDevice: nil, faults: [], notes: [], sources: [], fixWait: nil,
        summary: nil,
        startLock: StartLock(
          wifi: warning("connect a device first"), wifiBluetooth: warning("connect a device first")),
        locationRemedy: nil),
      map: MapModel(
        epoch: 0, capture: nil, title: nil, pinned: false, here: nil, totalAps: 0, legend: [],
        state: .position,
        territory: TerritoryModel(
          state: .off, age: nil, drawZoom: 0, mergeZoom: 0, tileMaxZoom: 0, tapZoom: 0,
          revision: 0, line: nil, told: nil, selected: nil, keepRadii: [], keepProgress: nil,
          keepTold: nil, stored: nil),
        streets: StreetsKeepModel(
          radii: [], progress: nil, told: nil, total: nil, areas: [], next: nil, order: nil)),
      captures: CapturesModel(loaded: true, rows: [], error: nil, job: nil),
      settings: SettingsModel(
        rows: [], bridgeTitle: nil,
        keys: KeysShown(wdgwars: nil, wigleName: nil, wigleToken: nil), excluded: [],
        excludedRefusal: nil, dirty: false, sd: nil, canFormatSd: false, sdFormat: nil,
        units: Units(distance: .meters, temperature: .celsius), faults: [], excludedLock: nil,
        newExcluded: nil))

    // Each model below is an earlier one, changed, so a field the binding adds is given once.

    /// Two devices set up, with none connected.
    static let paired = noDevice.with { model in
      model.device.connect.searched = true
      model.device.connect.nearby = [
        NearbyBridge(name: "wartui 44:C0", key: "44:C0", remembered: true),
        NearbyBridge(name: "wartui 96:C4", key: "96:C4", remembered: false),
      ]
    }

    static let connecting = noDevice.with { model in
      model.stage = .connecting
      model.link = LinkModel(
        kind: .bluetooth, up: false, line: hint("connecting to the device"))
      model.device.connect.progress = [hint("connecting to 44:C0")]
      model.scan.headline = hint("connecting to the device")
      let lock = warning("the device has not answered yet")
      model.scan.startLock = StartLock(wifi: lock, wifiBluetooth: lock)
    }

    /// A connect that failed, on a device that forgot this iPhone.
    static let problem = problem(on: .phone)

    /// The same failure, worded for `form`.
    static func problem(on form: HostForm) -> AppModel {
      noDevice.with { model in
        model.device.connect.problem = Problem(
          line: TextLine(text: "the device forgot this \(noun(of: form))", tone: .fault),
          detail: [
            hint(
              "power-cycle the device, then tap TRY AGAIN within 2 minutes to pair again")
          ],
          remedy: .retry, bridge: "44:C0", over: .bluetooth)
      }
    }

    /// After a DISCONNECT that ended a capture, while the core says its file was saved.
    static let disconnected = noDevice.with { model in
      model.notice = Notice(
        id: 1, line: ok("disconnected; wartui-2026-12-08-14-22-33.db saved"))
    }

    /// A simulated device on a full carrier, with no capture running.
    static let idle = noDevice.with { model in
      model.stage = .idle
      model.link = LinkModel(kind: .simulated, up: true, line: ok("SIM up"))
      model.device.bridge = BridgeCard(
        name: text("device 44:C0"), link: ok("simulated"), firmware: text("firmware 0.7.0"),
        uptime: text("up 2 h 14 min"), temperature: text("41 °C"), fan: text("fan 40%, 3,200 rpm"),
        sd: text("SD 29.7 GB, 29.6 GB free"), bonds: text("0 of 4 pairings used"), pairing: .closed,
        pairingLock: nil, pairingOffered: true, forgetLock: nil, forgetConfirm: [])
      model.device.slots = 14
      model.device.nodes = (0..<14).map { node(in: $0) }
      model.device.nodesLine = text("14 ok")
      model.scan.headline = text("idle - 14 of 14 nodes ready")
      model.scan.position = warning("pos none")
      model.scan.nodesOk = 14
      model.scan.nodesTotal = 14
      model.scan.nodesLine = text("14 of 14 ok")
      model.scan.slots = 14
      model.scan.nodes = (0..<14).map { NodeMark(tile: $0, label: "N\($0 + 1)", tone: .ok) }
      model.scan.startLock = StartLock(wifi: nil, wifiBluetooth: nil)
      model.settings.rows = [
        row(.waitForFix, "on", group: .phone, kind: .switch(on: true)),
        row(.rememberBridge, "on", group: .phone, kind: .switch(on: true)),
        row(.pool, "US"), row(.planner, "weighted"),
        row(.sparseNodes, "auto", canStepDown: false), row(.fan, "40%"),
        row(
          .wardriveEsp, "on", kind: .switch(on: true),
          note: warning("any phone in range can connect")),
        row(.sdLog, "on", kind: .switch(on: true)), row(.sdSpeed, "20 MHz"),
        row(.gpsRate, "5 Hz", canStepUp: false),
      ]
      model.settings.bridgeTitle = text("device 44:C0")
      model.settings.sd = text("SD 29.7 GB, 29.6 GB free")
      model.settings.canFormatSd = true
    }

    /// A device over Bluetooth, one node stale and one place on the carrier empty, with a receiver.
    static let connected = idle.with { model in
      model.link = LinkModel(kind: .bluetooth, up: true, line: ok("44:C0 up"))
      model.device.bridge?.link = ok("MTU 247")
      model.device.bridge?.firmware = text("firmware 3.1.8")
      model.device.bridge?.bonds = text("2 of 4 pairings used")
      model.device.bridge?.pairingOffered = false
      model.device.bridge?.forgetConfirm = forgetConfirm(on: .phone)
      model.device.nodes.removeLast()
      model.device.nodes[3].status = warning("stale")
      model.device.nodes[3].tail = "57:84"
      model.device.nodesLine = warning("12 ok, 1 stale")
      model.device.receiver = ReceiverCard(
        status: ok("3D fix (DGPS)"),
        solution: ["9 satellites used", "12:34:56 UTC", "altitude 41 m", "speed 0 km/h"].map(text),
        sky: [])
    }

    /// The same device as a run begins, when three of its nodes have reported and N4 has not.
    static let joining = connected.with { model in
      model.device.nodes.removeLast(model.device.nodes.count - 3)
      model.device.nodesLine = text("3 ok")
    }

    /// Two runs that begin and go on, then the device going and coming back.
    static let runsAndReturn = [joining, connected, joining, connected, noDevice, connected]

    /// The same device with a faster fan staged.
    static let settingsChanged = connected.with { model in
      for index in model.settings.rows.indices where model.settings.rows[index].row == .fan {
        model.settings.rows[index].value = text("60%")
      }
      model.settings.dirty = true
    }

    /// The same change, with what FORGET ALL PAIRINGS asks worded for `form`.
    static func settingsChanged(on form: HostForm) -> AppModel {
      settingsChanged.with { $0.device.bridge?.forgetConfirm = forgetConfirm(on: form) }
    }

    /// The same device while its satellites are on screen.
    static let connectedSky = connected.with { model in
      model.device.receiver?.sky = [
        SkyRow(system: "GPS", prn: 5, snr: 41, used: true),
        SkyRow(system: "GPS", prn: 12, snr: 38, used: true),
        SkyRow(system: "Galileo", prn: 7, snr: 29, used: false),
        SkyRow(system: "GLONASS", prn: 3, snr: nil, used: false),
      ]
    }

    static let waiting = idle.with { model in
      model.stage = .waitingForFix
      model.scan.headline = warning("waiting for a fix before the scan starts")
      model.scan.scansBluetooth = true
      model.scan.elapsedS = 12
      model.scan.fixWait = FixWaitModel(line: warning("device gps: searching"), waitedS: 12)
      model.scan.startLock = StartLock(
        wifi: warning("a scan is running"), wifiBluetooth: warning("a scan is running"))
    }

    static let running = waiting.with { model in
      model.stage = .scanning
      model.scan.headline = ok("scan wifi + bt")
      model.scan.elapsedS = 2537
      model.scan.fixWait = nil
      model.scan.uniqueWifi = 1204
      model.scan.uniqueWifiByBand = WifiBandTotals(ghz24: 412, ghz5: 792, ghz6: 0)
      model.scan.uniqueBluetooth = 318
      model.scan.wifiSightings = 48_912
      model.scan.bluetoothSightings = 6_204
      model.scan.chart = SampleBars.bars
    }

    /// A capture of Wi-Fi alone, one node stale and one place on the carrier empty.
    static let runningWifi = running.with { model in
      model.scan.headline = ok("scan wifi")
      model.scan.scansBluetooth = false
      model.scan.uniqueBluetooth = 0
      model.scan.bluetoothSightings = 0
      model.scan.nodes.removeLast()
      model.scan.nodes[3].tone = .warning
      model.scan.nodesOk = 12
      model.scan.nodesTotal = 13
      model.scan.nodesLine = warning("12 of 13 ok   N4 stale")
      model.scan.faults = [warning("N4 stale")]
      model.scan.notes = [hint("storage 812 MB free: the capture stops at 256 MB")]
    }

    /// A capture still open after the device forgot this iPhone.
    static let runningLinkDown = runningWifi.with { model in
      model.link = LinkModel(
        kind: .bluetooth, up: false,
        line: TextLine(
          text: "link down: pairing lost; disconnect, then connect to pair again", tone: .fault))
      for index in model.scan.nodes.indices { model.scan.nodes[index].tone = .warning }
      model.scan.nodesOk = 0
      model.scan.nodesLine = warning(
        "0 of 13 ok   " + model.scan.nodes.map { "\($0.label) stale" }.joined(separator: ", "))
      model.scan.faults = []
    }

    static let stopping = running.with { model in
      model.stage = .stopping
      model.scan.headline = hint("the scan is stopping")
      model.scan.startLock = StartLock(
        wifi: warning("the scan is stopping"), wifiBluetooth: warning("the scan is stopping"))
    }

    static let summary = idle.with { model in
      model.stage = .summary
      model.scan.summary = SummaryModel(
        file: "wartui-2026-12-08-14-22-33.db", written: 55_116, dropped: 0, reason: nil,
        elapsedS: 2537, uniqueWifi: 1204,
        uniqueWifiByBand: WifiBandTotals(ghz24: 412, ghz5: 792, ghz6: 0), wifiSightings: 48_912,
        bluetooth: BluetoothTotals(unique: 318, sightings: 6_204), sources: [])
    }

    /// The stored excluded list could not be read, which locks every START, and one other setting is
    /// back to its default.
    static let listUnreadable = noDevice.with { $0.loseExcludedList() }

    /// The question START NEW LIST asks.
    static let newList = listUnreadable.with { model in
      model.settings.newExcluded = Confirm(
        ticket: 1,
        line: warning(
          "the networks you excluded before will be recorded until you add them again"))
    }

    /// The same list, over a device that could scan.
    static let idleListUnreadable = idle.with { $0.loseExcludedList() }

    /// A node that is well, in the slot `tile`. On a full carrier a link's slot byte is its tile.
    private static func node(in tile: UInt8) -> NodeCard {
      NodeCard(
        slot: tile, tile: tile, label: "N\(tile + 1)", status: ok("alive"), tail: "10:\(tile + 11)",
        firmware: text("v0.14.2"), share: text("1-11,36-48"), sightings: 48_912, batchesLost: 0,
        temperature: text("52 °C"), supply: nil, powerCycleLock: nil)
    }

    /// One of the settings, which steps both ways unless it is at an end.
    private static func row(
      _ row: SettingsRow, _ value: String, group: SettingsGroup = .bridge, kind: RowKind = .stepper,
      canStepDown: Bool = true, canStepUp: Bool = true, note: TextLine? = nil
    ) -> RowCard {
      RowCard(
        row: row, group: group, kind: kind, value: text(value), lock: nil, canStepDown: canStepDown,
        canStepUp: canStepUp, note: note)
    }

    /// What the core calls the host it runs on.
    private static func noun(of form: HostForm) -> String {
      switch form {
      case .phone: "iPhone"
      case .tablet: "iPad"
      }
    }

    /// What FORGET ALL PAIRINGS asks.
    private static func forgetConfirm(on form: HostForm) -> [TextLine] {
      [
        "forget every pairing?",
        "the device will disconnect this \(noun(of: form)). to reconnect, tap TRY AGAIN and pick "
          + "the device again.",
        "you must also pair every other phone and computer again. on all but an iPhone or iPad, "
          + "first forget the device in Bluetooth settings.",
      ].map(text)
    }

    private static func text(_ text: String) -> TextLine { TextLine(text: text, tone: .text) }
    private static func hint(_ text: String) -> TextLine { TextLine(text: text, tone: .hint) }
    private static func ok(_ text: String) -> TextLine { TextLine(text: text, tone: .ok) }
    fileprivate static func warning(_ text: String) -> TextLine {
      TextLine(text: text, tone: .warning)
    }
  }

  nonisolated extension AppModel {
    /// This model with `change` made to it.
    fileprivate func with(_ change: (inout AppModel) -> Void) -> AppModel {
      var model = self
      change(&model)
      return model
    }

    fileprivate mutating func loseExcludedList() {
      settings.faults = [
        SampleModel.warning("excluded ssids could not be read: start a new list to scan again"),
        SampleModel.warning("wait for gps could not be read: back to on"),
      ]
      settings.excludedLock = SampleModel.warning(
        "the excluded ssids could not be read: start a new list to change them")
      let lock = SampleModel.warning(
        "the excluded ssids could not be read: start a new list in Settings")
      scan.startLock = StartLock(wifi: lock, wifiBluetooth: lock)
    }
  }
#endif
