// The binding end to end from Swift: the app core run from intents over a simulated fleet behind
// this build, through an update from a release served on this machine, a capture, its export and
// an upload refused as test data, then the app core over a radio written here that loops back to
// a simulated bridge. Also the first example a phone developer reads: the loopback driver is
// shaped as a `CBPeripheralDelegate` adapter is. Nothing here reaches a site off this machine.

import Foundation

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

/// Run `work`, failing the program if it takes longer than `seconds`.
func within<T>(
    _ what: String, seconds: Double = deadline, _ work: () async throws -> T
) async rethrows -> T {
    let watchdog = DispatchWorkItem { fail("no \(what) within \(seconds) s") }
    DispatchQueue.global().asyncAfter(deadline: .now() + seconds, execute: watchdog)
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
/// fix, its summary, its export and its upload refused as test data.
func app(_ dir: URL) async throws {
    let release = ReleaseServer.start(tag: tag)
    let location = LocationFeed()
    let store = MemoryStore()
    let secrets = MemorySecrets()
    let settings = try Settings.open(store: store, secrets: secrets)
    let captures = dir.appendingPathComponent("app-captures")
    let config = AppConfig(
        capturesDir: captures.path,
        tempDir: dir.path,
        dataDir: dir.appendingPathComponent("app-data").path,
        build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: tag)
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
        guard secrets.text?.contains(key) == true else {
            fail("the secret store holds \(secrets.text ?? "nothing")")
        }
        guard store.text?.contains(key) != true else { fail("the key is in the settings") }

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
            $0.stage == .scanning && $0.scan.position.text == "pos (phone) ±5 m"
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
            model.captures.rows.contains { $0.capture == name && !$0.running && $0.can.export == nil }
        }
        try app.send(intent: .captures(.export(capture: name)))
        let exported = await until(app, "the export") {
            if case .exported? = $0.captures.job { return true }
            if case .failed? = $0.captures.job { return true }
            return false
        }
        guard case .exported(_, let files, _)? = exported.captures.job,
            files.count == 1, files[0].hasSuffix(".csv.gz"),
            FileManager.default.fileExists(atPath: captures.appendingPathComponent(files[0]).path)
        else { fail("the export: \(String(describing: exported.captures.job))") }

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
    let settings = try Settings.open(store: store, secrets: MemorySecrets())
    let config = AppConfig(
        capturesDir: dir.appendingPathComponent("loopback-captures").path,
        tempDir: dir.path,
        dataDir: dir.appendingPathComponent("loopback-data").path,
        build: HostBuild(hostVersion: "smoke", hostCommit: nil, releaseTag: nil)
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
            while store.text?.contains("\"\(peer)\"") != true {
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
