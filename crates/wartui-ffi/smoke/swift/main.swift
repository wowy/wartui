// The binding end to end from Swift: a simulated capture steered and exported, its nodes updated
// between captures, then one over a radio written here that loops back to a simulated bridge, the
// first capture refused for upload as test data, and a capture the app core runs from intents.
// Also the first example a phone developer reads: the loopback driver is shaped as a
// `CBPeripheralDelegate` adapter is.

import Foundation

/// The longest any wait takes, in seconds.
let deadline: Double = 30

/// The key the loopback radio knows its one bridge by.
let peer = "loopback"

func fail(_ why: String) -> Never {
    FileHandle.standardError.write(Data("FAILED: \(why)\n".utf8))
    exit(1)
}

/// Run `work`, failing the program if it takes longer than the deadline.
func within<T>(_ what: String, _ work: () async throws -> T) async rethrows -> T {
    let watchdog = DispatchWorkItem { fail("no \(what) within \(deadline) s") }
    DispatchQueue.global().asyncAfter(deadline: .now() + deadline, execute: watchdog)
    defer { watchdog.cancel() }
    return try await work()
}

/// Keeps every log line the library sends.
final class Lines: LogSink, @unchecked Sendable {
    private let lock = NSLock()
    private var kept: [String] = []

    func log(level: LogLevel, target: String, message: String) {
        lock.lock()
        kept.append("\(level) \(target) \(message)")
        lock.unlock()
    }

    var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return kept.count
    }
}

/// Settings kept in memory, where an app would use its own storage.
final class MemoryStore: SettingsStore, @unchecked Sendable {
    private let lock = NSLock()
    private var stored: String?

    var text: String? {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }

    func load() -> String? { text }

    func save(text: String, secret: Bool) {
        lock.lock()
        stored = text
        lock.unlock()
    }

    func place() -> String { "memory" }
}

/// API keys kept in memory, where an app would use the Keychain.
final class MemorySecrets: SecretStore, @unchecked Sendable {
    private let lock = NSLock()
    private var stored: String?

    var text: String? {
        lock.lock()
        defer { lock.unlock() }
        return stored
    }

    func load() -> String? { text }

    func save(text: String) {
        lock.lock()
        stored = text
        lock.unlock()
    }
}

/// A radio whose one bridge is `sim`. Each request returns at once and is answered later on the
/// `gatt` queue, as a `CBPeripheralDelegate` answers on its own queue.
final class LoopbackDriver: RadioDriver, @unchecked Sendable {
    private let sim: WireSim
    private let gatt = DispatchQueue(label: "gatt")
    private let lock = NSLock()
    private var radio: Radio?
    private var pump: Task<Void, Never>?

    init(sim: WireSim) { self.sim = sim }

    func attach(_ radio: Radio) {
        lock.lock()
        self.radio = radio
        lock.unlock()
    }

    /// Stop pumping notifications.
    func detach() {
        lock.lock()
        pump?.cancel()
        radio = nil
        lock.unlock()
    }

    private var attached: Radio? {
        lock.lock()
        defer { lock.unlock() }
        return radio
    }

    private func answer(_ request: UInt64, _ outcome: Completion) {
        gatt.async { self.attached?.completed(request: request, outcome: outcome) }
    }

    func pairsOnConnect() -> Bool { true }

    func recall(request: UInt64, key: String) { answer(request, .recalled(known: false)) }

    func known(request: UInt64) { answer(request, .known(bridges: [])) }

    func startScan(request: UInt64) {
        answer(request, .done)
        let id = sim.id()
        let heard = Heard(peer: peer, id: id, name: nil, live: true)
        gatt.async { self.attached?.heard(device: heard) }
    }

    func stopScan() {}

    func connect(request: UInt64, peer: String, mayPair: Bool) {
        answer(request, .connected(made: true))
    }

    func abandon(peer: String) {}

    func discover(request: UInt64, peer: String) { answer(request, .done) }

    func subscribe(request: UInt64, peer: String) {
        answer(request, .done)
        lock.lock()
        defer { lock.unlock() }
        guard pump == nil else { return }
        // Each notification's value, as `peripheral(_:didUpdateValueFor:error:)` would hand it
        // over.
        pump = Task { [sim] in
            while !Task.isCancelled, let value = await sim.notified() {
                self.attached?.notified(peer: peer, bytes: value)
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

/// Counts the steps a node update reports.
final class Counting: NodeUpdateListener, @unchecked Sendable {
    private let lock = NSLock()
    private var calls = 0

    func progress(progress: NodeUpdateProgress) {
        lock.lock()
        calls += 1
        lock.unlock()
    }

    var count: Int {
        lock.lock()
        defer { lock.unlock() }
        return calls
    }
}

/// Follow `session`'s views until `done` holds for one, within the deadline.
func until(_ session: Session, _ what: String, _ done: (View) -> Bool) async -> View {
    await within(what) {
        var viewed = await session.nextView(after: 0)
        while let shown = viewed, !done(shown.view) {
            viewed = await session.nextView(after: shown.seq)
        }
        guard let shown = viewed else { fail("the capture ended waiting for \(what)") }
        return shown.view
    }
}

/// What a settings screen holds before the operator moves a row: nothing to send.
func unmoved(_ settings: Settings, _ view: View?) -> SettingsEdit {
    let saved = settings.saved()
    return SettingsEdit(
        rememberBridge: saved.rememberBridge,
        waitForFix: saved.waitForFix,
        apiKeys: saved.apiKeys,
        excludedSsids: view?.settings.excludedSsids ?? saved.excludedSsids
    )
}

func capture(_ db: URL) -> CaptureConfig {
    CaptureConfig(
        dbPath: db.path,
        notes: nil,
        recordRaw: false,
        build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: nil)
    )
}

/// A simulated capture, placed by a fix the platform pushes, steered, then exported, and its nodes
/// updated over the link once it has stopped. Returns the capture's location.
func simulated(_ dir: URL) async throws -> URL {
    let db = dir.appendingPathComponent("simulated.db")
    let location = LocationFeed()
    let settings = Settings.unsaved()
    let link = Link.simulated(nodes: 3)
    let session = try await Session.start(
        config: capture(db),
        link: link,
        settings: settings,
        position: PositionSources(bridgeReceiver: false, location: location, fixed: nil),
        health: HealthFeed()
    )
    let shown = await until(session, "three nodes, the link up and the pool") {
        $0.nodes.count == 3 && $0.link.up && $0.settings.pool != nil
    }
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
    _ = await until(session, "rows placed by the platform") {
        $0.position.located && $0.position.source == .platform
    }
    // The operator moves the pool; the view shows it once the bridge holds it.
    let pool: ChannelPool = shown.settings.pool == .eu ? .us : .eu
    var edit = unmoved(settings, shown)
    edit.pool = pool
    let applied = try session.apply(edit: edit)
    guard applied.saved == .nowhere else { fail("unsaved settings were saved: \(applied.saved)") }
    _ = await until(session, "the pool moved") { $0.settings.pool == pool }
    _ = await until(session, "every node heartbeating and heard") { view in
        view.nodes.count == 3 && view.nodes.allSatisfy { $0.firmware != nil && $0.sightings > 0 }
    }
    let end = try await within("stop") { try await session.stop() }
    guard end.written > 0 else { fail("no rows were written") }
    guard FileManager.default.fileExists(atPath: db.path) else { fail("no capture at \(db.path)") }

    let csv = dir.appendingPathComponent("simulated.csv")
    let exported = try await within("export") {
        try await exportWigleCsv(
            settings: settings, dbPath: db.path, outPath: csv.path, options: ExportOptions(),
            appVersion: "smoke"
        )
    }
    // Gzipped, under the name with `.gz` added.
    let gz = dir.appendingPathComponent("simulated.csv.gz")
    guard exported.files == [gz.path] else { fail("the export wrote \(exported.files)") }
    guard FileManager.default.fileExists(atPath: gz.path) else { fail("no export at \(gz.path)") }
    guard exported.nodes.count == 3 else { fail("the export names \(exported.nodes.map(\.name))") }

    try await updateNodes(link)
    return db
}

/// Every node `link` hears updated, forced, to an image of the version they run.
func updateNodes(_ link: Link) async throws {
    let heard = try await within("a listen") { try await link.hearNodes(periodMs: 3_000) }
    // No slot named: every node heard.
    guard let version = try heard.targets(slots: []).first?.capabilities.version else {
        fail("no node heard")
    }
    let image = try NodeImage.parse(bytes: testingNodeImage(board: .esp32c5, version: version))
    let plan = try heard.plan(slots: [], images: [image], force: true)
    guard plan.chosen() == 3 else { fail("the plan chooses \(plan.rows())") }
    let counting = Counting()
    let updated = try await within("the update") {
        try await link.updateNodes(plan: plan, stopper: nil, listener: counting)
    }
    guard updated.failed == nil, updated.outcomes.count == 3 else { fail("updated: \(updated)") }
    for ended in updated.outcomes {
        guard case .done = ended.outcome else { fail("updated: \(updated)") }
    }
    guard counting.count > 0 else { fail("the listener heard nothing") }
}

/// A simulated capture is test data, which is never uploaded. This contacts nothing.
func refusedAsTestData(_ settings: Settings, _ db: URL) async throws {
    do {
        _ = try await prepareUpload(
            settings: settings, dbPath: db.path, options: UploadOptions(appVersion: "smoke")
        )
        fail("a simulated capture was prepared for upload")
    } catch UploadRefusal.TestData {
        // As it should be.
    }
}

/// A capture over the loopback radio: the bridge picked from those nearby and announced before the
/// capture, remembered in the settings, and an API key typed in afterwards kept in the secret
/// store. Returns the settings, which hold the key.
func loopback(_ dir: URL) async throws -> Settings {
    let driver = LoopbackDriver(sim: WireSim.start(nodes: 3, mtu: 185))
    let radio = Radio(driver: driver)
    driver.attach(radio)
    let nearby = try await within("bridges nearby") {
        try await bridgesNearby(radio: radio, forMs: 500)
    }
    guard nearby.count == 1, nearby[0].peer == peer, nearby[0].live else {
        fail("nearby: \(nearby)")
    }
    let bridge = nearby[0].tail

    let store = MemoryStore()
    let secrets = MemorySecrets()
    let settings = try Settings.open(store: store, secrets: secrets)
    let link = try Link.bluetooth(radio: radio, settings: settings, bridge: bridge)
    let announced = try await within("the announcement") {
        try await link.ready(withinMs: 15_000, listener: nil)
    }
    guard announced.bridge.macTail == bridge else { fail("announced \(announced.bridge)") }
    let session = try await Session.start(
        config: capture(dir.appendingPathComponent("loopback.db")),
        link: link,
        settings: settings,
        position: PositionSources(bridgeReceiver: false, location: nil, fixed: nil),
        health: nil
    )
    _ = await until(session, "three nodes and a bridge") { $0.nodes.count == 3 && $0.bridge != nil }
    try await within("stop") {
        _ = try await session.stop()
        try await link.close()
    }
    driver.detach()
    guard let saved = store.text, saved.contains("\"\(peer)\"") else {
        fail("the bridge was not remembered: \(store.text ?? "nothing")")
    }

    // Obviously fake.
    let key = "AAAAAAAAAA"
    var typed = unmoved(settings, nil)
    typed.apiKeys.wdgwars = key
    guard case .at = try settings.save(edit: typed) else { fail("the key was not saved") }
    guard secrets.text?.contains(key) == true else {
        fail("the secret store holds \(secrets.text ?? "nothing")")
    }
    guard store.text?.contains(key) == false else { fail("the key is in the settings") }
    return settings
}

/// Follow `app`'s models until `done` holds for one, within the deadline.
func until(_ app: WartuiApp, _ what: String, _ done: (AppModel) -> Bool) async -> AppModel {
    await within(what) {
        var numbered: AppModelNumbered? = app.model()
        while let shown = numbered, !done(shown.value) {
            numbered = await app.nextModel(after: shown.seq)
        }
        guard let shown = numbered else { fail("the app shut down waiting for \(what)") }
        return shown.value
    }
}

/// A capture the app core runs from intents: the territory overlay asking for a key, the
/// simulator, a Wi-Fi and Bluetooth scan placed by a pushed fix, and its summary.
func app(_ dir: URL) async throws {
    let location = LocationFeed()
    let captures = dir.appendingPathComponent("app-captures")
    let config = AppConfig(
        capturesDir: captures.path,
        tempDir: dir.path,
        dataDir: dir.appendingPathComponent("app-data").path,
        build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: nil)
    )
    let app = try WartuiApp.start(
        config: config, radio: nil, settings: Settings.unsaved(), location: location, health: nil
    )
    // Shut down on a thrown error too, as `defer` cannot await. A `fail` exits at once.
    do {
        // The territory overlay with no WDGWars key asks for one, and contacts nothing.
        let prefs = TerritoryPrefs(shown: true, refresh: .threeHours)
        try app.send(intent: WartuiIntent.map(.territories(prefs)))
        _ = await until(app, "the overlay asking for a key") {
            $0.map.territory.state == .needsKey
        }
        try app.send(intent: WartuiIntent.device(.simulate(nodes: 3)))
        _ = await until(app, "idle on three nodes") { $0.stage == .idle && $0.scan.nodesOk == 3 }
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
            $0.stage == .scanning && $0.scan.position.text == "pos (phone) ±5 m"
                && $0.scan.noticePosition == "pos ±5 m" && $0.scan.scansBluetooth
                && $0.scan.wifiSightings > 0
        }
        try app.send(intent: .scan(.stop))
        let stopped = await until(app, "the summary") { $0.stage == .summary }
        guard let summary = stopped.scan.summary, summary.written > 0 else {
            fail("the summary: \(String(describing: stopped.scan.summary))")
        }
        let file = captures.appendingPathComponent(summary.file)
        guard FileManager.default.fileExists(atPath: file.path) else {
            fail("no capture at \(file.path)")
        }
    } catch {
        await within("shutdown") { await app.shutdown() }
        throw error
    }
    await within("shutdown") { await app.shutdown() }
    guard await app.nextModel(after: app.model().seq) == nil else { fail("models after shutdown") }
}

let lines = Lines()
guard logTo(sink: lines, level: .info) else { fail("a log sink was already set") }
let dir = FileManager.default.temporaryDirectory
    .appendingPathComponent("wartui-smoke-\(ProcessInfo.processInfo.globallyUniqueString)")
do {
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    let simulatedDb = try await simulated(dir)
    let keyed = try await loopback(dir)
    try await refusedAsTestData(keyed, simulatedDb)
    try await app(dir)
} catch {
    fail("\(error)")
}
guard lines.count > 0 else { fail("the log sink saw nothing") }
print("OK")
