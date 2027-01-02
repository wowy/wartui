// The binding end to end from Swift: the app core run from intents over a simulated fleet behind
// this build, through an update from a release served on this machine, a capture, a share of it as
// a CSV and an upload refused as test data, then the app core over a radio written here that loops
// back to a simulated bridge. Also the first example a phone developer reads: the loopback driver
// answers each request later and in order, from a stream, where a `CBPeripheralDelegate` adapter
// answers from its delegate's queue. Nothing here reaches a site off this machine.

import Foundation
import Synchronization

/// The longest any wait takes, in seconds.
let deadline: Double = 30

/// The longest the update takes, in seconds. It listens 12 s for the nodes before it sends, and a
/// run on a laptop takes 12 s in all, so this leaves a slow runner five times that.
let updateDeadline: Double = 60

/// The release the app's build names, which `ReleaseServer` serves.
let tag = "v9.9.9"

/// Where the upload sites are: a port nothing listens on, so nothing is sent anywhere.
let nowhere = "http://127.0.0.1:9"

/// The key the loopback radio knows its one bridge by.
let peer = "loopback"

func fail(_ why: String) -> Never {
  FileHandle.standardError.write(Data("FAILED: \(why)\n".utf8))
  exit(1)
}

/// Run `work`, failing the program if it takes longer than `seconds`. The watchdog is a child task,
/// which leaving this scope cancels, so its sleep throws and it never reaches `fail`.
func within<T>(
  _ what: String, seconds: Double = deadline, _ work: () async throws -> T
) async rethrows -> T {
  async let _: Void = {
    try await Task.sleep(for: .seconds(seconds))
    fail("no \(what) within \(seconds) s")
  }()
  return try await work()
}

/// Keeps every log line the library sends.
final class Lines: LogSink {
  private let kept = Mutex<[String]>([])

  func log(level: LogLevel, target: String, message: String) {
    kept.withLock { $0.append("\(level) \(target) \(message)") }
  }

  var count: Int { kept.withLock { $0.count } }
}

/// Settings kept in memory, where an app would use its own storage.
final class MemoryStore: SettingsStore {
  private let stored = Mutex<[String: StoredValue]>([:])

  func get(key: String) -> StoredValue? { stored.withLock { $0[key] } }

  func save(changes: [SettingChange]) {
    stored.withLock { stored in
      for change in changes { stored[change.key] = change.value }
    }
  }

  /// Whether any setting is `text`.
  func holds(_ text: String) -> Bool { stored.withLock { $0.values.contains(.text(text)) } }
}

/// API keys kept in memory, where an app would use the Keychain.
final class MemorySecrets: SecretStore {
  private let stored = Mutex<[String: String]>([:])

  func get(key: String) -> String? { stored.withLock { $0[key] } }

  func save(key: String, value: String?) { stored.withLock { $0[key] = value } }
}

/// A radio whose one bridge is `sim`. Each request returns at once and yields its answer to a
/// stream, which one task reads and hands to the attached radio in order. That task stands in for
/// the queue a `CBPeripheralDelegate` answers on. `detach` ends it and the pump.
final class LoopbackDriver: RadioDriver {
  /// What the radio is told off the caller's thread.
  private enum Event {
    case answered(request: UInt64, outcome: Completion)
    case heard(Heard)
  }

  private struct State {
    var radio: Radio?
    var delivery: Task<Void, Never>?
    var pump: Task<Void, Never>?
  }

  private let sim: WireSim
  private let events: AsyncStream<Event>
  private let yielding: AsyncStream<Event>.Continuation
  private let state = Mutex(State())

  init(sim: WireSim) {
    self.sim = sim
    (events, yielding) = AsyncStream.makeStream()
  }

  /// Report to `radio`, and start reading the stream.
  func attach(_ radio: Radio) {
    state.withLock { state in
      state.radio = radio
      guard state.delivery == nil else { return }
      state.delivery = Task {
        for await event in events {
          switch event {
          case .answered(let request, let outcome):
            attached?.completed(request: request, outcome: outcome)
          case .heard(let device):
            attached?.heard(device: device)
          }
        }
      }
    }
  }

  /// Stop answering requests and pumping notifications.
  func detach() {
    state.withLock { state in
      state.radio = nil
      state.delivery?.cancel()
      state.pump?.cancel()
    }
    yielding.finish()
  }

  private var attached: Radio? { state.withLock { $0.radio } }

  private func answer(_ request: UInt64, _ outcome: Completion) {
    yielding.yield(.answered(request: request, outcome: outcome))
  }

  func pairsOnConnect() -> Bool { true }

  func recall(request: UInt64, key: String) { answer(request, .recalled(known: false)) }

  func known(request: UInt64) { answer(request, .known(bridges: [])) }

  func startScan(request: UInt64) {
    answer(request, .done)
    let id = sim.id()
    let heard = Heard(peer: peer, id: id, name: nil, live: true)
    yielding.yield(.heard(heard))
  }

  func stopScan() {}

  func connect(request: UInt64, peer: String, mayPair: Bool) {
    answer(request, .connected(made: true))
  }

  func abandon(peer: String) {}

  func discover(request: UInt64, peer: String) { answer(request, .done) }

  func subscribe(request: UInt64, peer: String) {
    answer(request, .done)
    state.withLock { state in
      guard state.pump == nil else { return }
      // Each notification's value, as `peripheral(_:didUpdateValueFor:error:)` would hand it
      // over.
      state.pump = Task {
        while !Task.isCancelled, let value = await sim.notified() {
          attached?.notified(peer: peer, bytes: value)
        }
      }
    }
  }

  func mtu(peer: String) -> UInt16 { 185 }

  func write(request: UInt64, peer: String, bytes: Data, withResponse: Bool) {
    sim.write(bytes: bytes)
    answer(request, .done)
  }

  func isConnected(peer: String) -> Bool { true }

  func close(peer: String, unsubscribe: Bool) {}
}

/// Follow `app`'s models until `done` holds for one, within `seconds`.
func until(
  _ app: WartuiApp, _ what: String, seconds: Double = deadline, _ done: (AppModel) -> Bool
) async -> AppModel {
  await within(what, seconds: seconds) {
    var numbered: AppModelNumbered? = app.model()
    while let shown = numbered, !done(shown.value) {
      numbered = await app.nextModel(after: shown.seq)
    }
    guard let shown = numbered else { fail("the app shut down waiting for \(what)") }
    return shown.value
  }
}

/// Shut `app` down, and check its models end.
func shutDown(_ app: WartuiApp) async {
  await within("shutdown") { await app.shutdown() }
  guard await app.nextModel(after: app.model().seq) == nil else { fail("models after shutdown") }
}

/// The app core over a simulated fleet behind this build, run from intents: the territory overlay
/// asking for a key, an API key kept in the secret store, UPDATE bringing the nodes up to this
/// build from a release served on this machine, then a Wi-Fi and Bluetooth scan placed by a pushed
/// fix, its summary, its share as a CSV and its upload refused as test data.
func app(_ dir: URL) async throws {
  let release = ReleaseServer.start(tag: tag)
  let location = LocationFeed()
  let store = MemoryStore()
  let secrets = MemorySecrets()
  let settings = Settings.open(store: store, secrets: secrets)
  let captures = dir.appendingPathComponent("app-captures")
  let config = AppConfig(
    capturesDir: captures.path,
    tempDir: dir.path,
    dataDir: dir.appendingPathComponent("app-data").path,
    build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: tag),
    form: .phone,
    platform: .ios
  )
  let app = try WartuiApp.startWithFleetBehind(
    config: config,
    location: location,
    settings: settings,
    endpoints: UploadEndpoints(wdgwars: nowhere, wigle: nowhere),
    releasesBase: release.base()
  )
  // Shut down on a thrown error too, as `defer` cannot await. A `fail` exits at once.
  do {
    // The territory overlay with no WDGWars key asks for one, and contacts nothing.
    let prefs = TerritoryPrefs(shown: true, refresh: .threeHours)
    try app.send(intent: WartuiIntent.map(.territories(prefs)))
    _ = await until(app, "the overlay asking for a key") {
      $0.map.territory.state == .needsKey
    }
    try app.send(intent: .device(.simulate(nodes: 3)))
    _ = await until(app, "idle on three nodes, offering an update") {
      $0.stage == .idle && $0.device.nodes.count == 3 && $0.device.update.offer != nil
    }

    // Obviously fake.
    let key = "AAAAAAAAAA"
    try app.send(intent: .settings(.setKey(key: .wdgwars, text: key)))
    try app.send(intent: .settings(.apply))
    _ = await until(app, "the key shown") { $0.settings.keys.wdgwars != nil }
    guard secrets.get(key: "api-keys.wdgwars") == key else {
      fail("the secret store holds \(secrets.get(key: "api-keys.wdgwars") ?? "nothing")")
    }
    guard !store.holds(key) else { fail("the key is in the settings") }

    // A node behind this build is never assigned, so the fleet is brought up to date before
    // it can scan.
    try app.send(intent: .device(.update))
    let updated = await until(app, "the update", seconds: updateDeadline) {
      $0.stage == .idle && $0.device.update.outcome != nil
    }
    guard let outcome = updated.device.update.outcome, outcome.line.text == "3 nodes updated"
    else { fail("the update: \(String(describing: updated.device.update.outcome))") }
    try app.send(intent: .device(.dismissUpdate))
    _ = await until(app, "idle on three nodes, up to date") {
      $0.stage == .idle && $0.scan.nodesOk == 3 && $0.device.update.outcome == nil
        && $0.device.update.offer == nil
    }

    try app.send(intent: .scan(.start(bluetooth: true, utcOffsetS: 0)))
    _ = await until(app, "the wait for a fix") { $0.stage == .waitingForFix }
    // Synthetic and mid-ocean, taken now on this device's clock.
    let fix = LocationFix(
      lat: 10.0,
      lon: -40.0,
      altMsl: nil,
      accuracyM: 5.0,
      atMs: Int64(Date().timeIntervalSince1970 * 1000),
      mock: false
    )
    guard location.push(fix: fix) == .taken else { fail("the fix was refused") }
    _ = await until(app, "scanning, placed by the phone") {
      $0.stage == .scanning && $0.scan.position.text == "pos (iPhone) ±5 m"
        && $0.scan.noticePosition == "pos ±5 m" && $0.scan.scansBluetooth
        && $0.scan.wifiSightings > 0
    }
    try app.send(intent: .scan(.stop))
    let stopped = await until(app, "the summary") { $0.stage == .summary }
    guard let summary = stopped.scan.summary, summary.written > 0 else {
      fail("the summary: \(String(describing: stopped.scan.summary))")
    }
    let bands = summary.uniqueWifiByBand
    guard summary.uniqueWifi > 0, summary.wifiSightings > 0, bands.ghz24 + bands.ghz5 > 0,
      summary.elapsedS < 600
    else { fail("the summary's Wi-Fi: \(summary)") }
    // Started with Bluetooth, so its totals are there whatever was heard.
    guard summary.bluetooth != nil else { fail("no Bluetooth totals: \(summary)") }
    guard summary.sources.isEmpty else { fail("only the nodes scanned: \(summary)") }
    let name = summary.file
    guard FileManager.default.fileExists(atPath: captures.appendingPathComponent(name).path)
    else { fail("no capture named \(name)") }

    _ = await until(app, "the capture listed, stopped") { model in
      model.captures.rows.contains {
        $0.capture == name && !$0.running && $0.can.shareExport == nil
      }
    }
    try app.send(intent: .captures(.prepareShare(capture: name, what: .export, to: .save)))
    let shared = await until(app, "the CSV") {
      if case .shareReady? = $0.captures.job { return true }
      if case .failed? = $0.captures.job { return true }
      return false
    }
    guard case .shareReady(_, .save, let paths, _)? = shared.captures.job, paths.count == 1
    else { fail("the CSV: \(String(describing: shared.captures.job))") }
    // Resolved, since macOS names its temporary directory through a symlink.
    let csv = URL(fileURLWithPath: paths[0]).resolvingSymlinksInPath()
    let shares = dir.appendingPathComponent("shares").resolvingSymlinksInPath()
    guard csv.path.hasSuffix(".csv.gz"), csv.path.hasPrefix(shares.path + "/"),
      try csv.resourceValues(forKeys: [.isRegularFileKey]).isRegularFile == true
    else { fail("the CSV is at \(csv.path), not a file under \(shares.path)") }

    // A simulated capture is test data, which is never uploaded. This contacts nothing.
    try app.send(intent: .captures(.prepareUpload(which: .one(name))))
    let refused = await until(app, "the upload refused") {
      if case .uploadRefused? = $0.captures.job { return true }
      if case .uploadConfirm? = $0.captures.job { return true }
      return false
    }
    guard case .uploadRefused(let lines, false)? = refused.captures.job,
      lines.map(\.text) == ["a simulated capture is never uploaded"]
    else { fail("the upload: \(String(describing: refused.captures.job))") }
    try app.send(intent: .scan(.dismissSummary))
    _ = await until(app, "idle again") { $0.stage == .idle }
  } catch {
    await shutDown(app)
    throw error
  }
  await shutDown(app)
}

/// The app core over the loopback radio: the only device nearby connected to, with no device
/// named, and remembered in the settings.
func loopback(_ dir: URL) async throws {
  let driver = LoopbackDriver(sim: WireSim.start(nodes: 3, mtu: 185))
  let radio = Radio(driver: driver)
  driver.attach(radio)
  let store = MemoryStore()
  let settings = Settings.open(store: store, secrets: MemorySecrets())
  let config = AppConfig(
    capturesDir: dir.appendingPathComponent("loopback-captures").path,
    tempDir: dir.path,
    dataDir: dir.appendingPathComponent("loopback-data").path,
    build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: nil),
    form: .phone,
    platform: .ios
  )
  let app = try WartuiApp.start(
    config: config, radio: radio, settings: settings, location: nil, health: nil
  )
  do {
    try app.send(intent: .device(.connect(bridge: nil)))
    let idle = await until(app, "idle on three nodes over Bluetooth") {
      $0.stage == .idle && $0.scan.nodesOk == 3
    }
    guard idle.link.kind == .bluetooth else { fail("the link: \(idle.link)") }
    // Saved behind the announcement.
    try await within("the device remembered") {
      while store.get(key: "device.bluetooth-address") != .text(peer) {
        try await Task.sleep(for: .milliseconds(50))
      }
    }
  } catch {
    await shutDown(app)
    throw error
  }
  await shutDown(app)
  driver.detach()
}

let lines = Lines()
guard logTo(sink: lines, level: .info) else { fail("a log sink was already set") }
let dir = FileManager.default.temporaryDirectory
  .appendingPathComponent("wartui-smoke-\(ProcessInfo.processInfo.globallyUniqueString)")
do {
  try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
  try await app(dir)
  try await loopback(dir)
} catch {
  fail("\(error)")
}
guard lines.count > 0 else { fail("the log sink saw nothing") }
print("OK")
