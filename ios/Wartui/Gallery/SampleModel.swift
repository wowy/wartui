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
          searching: false, searched: false, nearby: [], progress: [], problem: nil, retryInS: nil),
        bridge: nil, slots: 0, nodes: [], nodesLine: hint("no nodes"), receiver: nil, faults: [],
        notes: [], disconnectConfirm: nil,
        update: UpdateModel(offer: nil, running: nil, outcome: nil)),
      scan: ScanModel(
        headline: hint("no device"),
        position: hint("pos none"),
        noticePosition: "pos none", scansBluetooth: false, elapsedS: nil, uniqueWifi: 0,
        uniqueWifiByBand: WifiBandTotals(ghz24: 0, ghz5: 0, ghz6: 0), uniqueBluetooth: 0,
        wifiSightings: 0, bluetoothSightings: 0, chart: [], nodesOk: 0, nodesTotal: 0,
        nodesLine: nil, noDevice: hint("no device connected: this phone's radios only"),
        faults: [], notes: [], sources: [], fixWait: nil, summary: nil,
        startLock: StartLock(wifi: nil, wifiBluetooth: nil), locationRemedy: nil),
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
        units: Units(distance: .meters, temperature: .celsius)))

    /// As long as a real one: iOS keeps the app's files under a directory named by a UUID.
    static let refused = SettingsError.Malformed(
      place: "/var/mobile/Containers/Data/Application/00000000-0000-0000-0000-000000000000/"
        + "Library/Application Support/wartui.toml",
      detail: "line 4, column 9")

    private static func hint(_ text: String) -> TextLine { TextLine(text: text, tone: .hint) }
  }
#endif
