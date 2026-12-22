// The shipped binding in an iOS simulator, with no `testing` feature: the static library loads,
// the Rust crates' license notices load, the app core saves a settings edit through a store written
// in Swift and reads it back, and it runs a capture from intents, exports it, offers no update to a
// current fleet, and a log sink hears it.

import Foundation
import Testing
import WartuiCore

/// The longest any wait takes.
let deadline: Duration = .seconds(30)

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

struct TimedOut: Error {
    let what: String
}

/// Run `work`, failing if it takes longer than the deadline.
func within<T: Sendable>(
    _ what: String, _ work: @escaping @Sendable () async throws -> T
) async throws -> T {
    try await withThrowingTaskGroup(of: T.self) { group in
        group.addTask { try await work() }
        group.addTask {
            try await Task.sleep(for: deadline)
            throw TimedOut(what: what)
        }
        defer { group.cancelAll() }
        return try await group.next()!
    }
}

/// Follow `app`'s models until `done` holds for one.
func until(
    _ app: WartuiApp, _ what: String, _ done: @escaping @Sendable (AppModel) -> Bool
) async throws -> AppModel {
    try await within(what) {
        var numbered: AppModelNumbered? = app.model()
        while let shown = numbered, !done(shown.value) {
            numbered = await app.nextModel(after: shown.seq)
        }
        guard let shown = numbered else { throw TimedOut(what: "\(what): the app shut down") }
        return shown.value
    }
}

/// An app over the simulator, its files in `dir`, with no radio and no health feed.
func simulating(
    _ dir: URL, location: LocationFeed? = nil, settings: Settings = Settings.unsaved()
) throws -> WartuiApp {
    try WartuiApp.start(
        config: AppConfig(
            capturesDir: dir.appendingPathComponent("captures").path,
            tempDir: dir.path,
            dataDir: dir.appendingPathComponent("data").path,
            build: HostBuild(hostVersion: "ios-test", hostCommit: nil, releaseTag: nil)
        ),
        radio: nil,
        settings: settings,
        location: location,
        health: nil
    )
}

/// Run `work` on `app`, and shut it down after, a thrown error included, as `defer` cannot await.
func running(_ app: WartuiApp, _ work: () async throws -> Void) async throws {
    do {
        try await work()
    } catch {
        _ = try? await within("shutdown") { await app.shutdown() }
        throw error
    }
    try await within("shutdown") { await app.shutdown() }
}

/// Scan Wi-Fi with no position source, which holds the scan for no fix, then stop: the capture's
/// file name.
func scannedAndStopped(_ app: WartuiApp) async throws -> String {
    try app.send(intent: WartuiIntent.device(.simulate(nodes: 3)))
    _ = try await until(app, "idle on three nodes") { $0.stage == .idle && $0.scan.nodesOk == 3 }
    try app.send(intent: .scan(.start(bluetooth: false, utcOffsetS: 0)))
    _ = try await until(app, "scanning") { $0.stage == .scanning && $0.scan.wifiSightings > 0 }
    try app.send(intent: .scan(.stop))
    let stopped = try await until(app, "the summary") { $0.stage == .summary }
    let summary = try #require(stopped.scan.summary)
    #expect(summary.written > 0)
    #expect(summary.uniqueWifi > 0 && summary.wifiSightings > 0)
    #expect(summary.bluetooth == nil, "the capture was started on Wi-Fi alone")
    #expect(summary.sources.isEmpty)
    return summary.file
}

/// A directory of its own under the test's temporary directory.
func freshDirectory() throws -> URL {
    let dir = FileManager.default.temporaryDirectory
        .appendingPathComponent("wartui-\(UUID().uuidString)")
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
    return dir
}

@Test func libraryLoadsWhenRunInASimulator() {
    #expect(linkUuids().service == "f2410001-d870-4eb6-a5a0-ed645732a877")
}

@Test func rustLicensesLoadWhenReadFromThePackage() throws {
    let text = try RustLicenses.text()
    // uniffi is the one crate every build of the binding links.
    #expect(text.contains("uniffi"))
}

@Test func settingsKeepAnEditMadeThroughTheAppCoreWhenStoreIsSwift() async throws {
    let store = MemoryStore()
    let dir = try freshDirectory()
    let app = try simulating(dir, settings: try Settings.open(store: store, secrets: nil))
    try await running(app) {
        // A list edit saves at once, with no device.
        try app.send(intent: .settings(.addExcluded("example-network")))
        _ = try await until(app, "the list in force") {
            $0.settings.excluded == ["example-network"]
        }
        // A phone row's step saves it through the store by itself.
        try app.send(intent: .settings(.step(row: .waitForFix, delta: 1)))
        _ = try await until(app, "the save") {
            $0.notice?.line.text == "gps wait from the next scan"
        }
    }
    let text = store.text ?? ""
    #expect(text.contains("example-network"), "the store holds \(text)")
    #expect(text.contains("wait-for-fix = false"), "the store holds \(text)")

    // Read back through the store's `load`.
    let second = try simulating(dir, settings: try Settings.open(store: store, secrets: nil))
    try await running(second) {
        let settings = second.model().value.settings
        #expect(settings.excluded == ["example-network"])
        let wait = try #require(settings.rows.first { $0.row == .waitForFix })
        #expect(wait.value.text == "off")
    }
}

@Test func appExportsACaptureWhenTemporaryDirectoryIsNamed() async throws {
    let dir = try freshDirectory()
    let app = try simulating(dir)
    try await running(app) {
        let name = try await scannedAndStopped(app)
        _ = try await until(app, "the capture listed, stopped") { model in
            model.captures.rows.contains {
                $0.capture == name && !$0.running && $0.can.export == nil
            }
        }
        try app.send(intent: .captures(.export(capture: name)))
        let exported = try await until(app, "the export") {
            if case .exported? = $0.captures.job { return true }
            if case .failed? = $0.captures.job { return true }
            return false
        }
        guard case .exported(_, let files, _)? = exported.captures.job else {
            Issue.record("the export: \(String(describing: exported.captures.job))")
            return
        }
        // Gzipped, beside the capture.
        #expect(files.count == 1 && files[0].hasSuffix(".csv.gz"))
        let gz = dir.appendingPathComponent("captures").appendingPathComponent(files[0])
        #expect(FileManager.default.fileExists(atPath: gz.path))
    }
}

@Test func logSinkHearsTheLibraryWhenACaptureRuns() async throws {
    let lines = Lines()
    #expect(logTo(sink: lines, level: .debug), "a log sink was already set")
    let app = try simulating(try freshDirectory())
    try await running(app) {
        try app.send(intent: WartuiIntent.device(.simulate(nodes: 1)))
        _ = try await until(app, "a log line") { _ in lines.count > 0 }
    }
    #expect(lines.count > 0)
}

@Test func appOffersNoUpdateWhenSimulatedFleetIsCurrent() async throws {
    let app = try simulating(try freshDirectory())
    try await running(app) {
        try app.send(intent: WartuiIntent.device(.simulate(nodes: 3)))
        let idle = try await until(app, "idle on three nodes") {
            $0.stage == .idle && $0.scan.nodesOk == 3
        }
        #expect(idle.device.update.offer == nil)
        try app.send(intent: .device(.update))
        // UPDATE with nothing behind says so, and starts nothing.
        let told = try await until(app, "the notice") {
            $0.notice?.line.text == "the device and its nodes are up to date"
        }
        #expect(told.stage == .idle)
        #expect(told.device.update.running == nil)
        #expect(told.device.update.outcome == nil)
    }
}

@Test func appScansOnTheSimulatorWhenDrivenByIntents() async throws {
    let dir = try freshDirectory()
    let captures = dir.appendingPathComponent("captures")
    let location = LocationFeed()
    let app = try WartuiApp.start(
        config: AppConfig(
            capturesDir: captures.path,
            tempDir: dir.path,
            dataDir: dir.appendingPathComponent("data").path,
            build: HostBuild(hostVersion: "ios-test", hostCommit: nil, releaseTag: nil)
        ),
        radio: nil,
        settings: Settings.unsaved(),
        location: location,
        health: nil
    )
    // Shut down on every path, a thrown error included, as `defer` cannot await.
    do {
        try app.send(intent: WartuiIntent.device(.simulate(nodes: 3)))
        _ = try await until(app, "idle on three nodes") {
            $0.stage == .idle && $0.scan.nodesOk == 3
        }
        try app.send(intent: .scan(.start(bluetooth: true, utcOffsetS: 0)))
        _ = try await until(app, "the wait for a fix") { $0.stage == .waitingForFix }
        // Synthetic and mid-ocean, taken now on this device's clock.
        let fix = LocationFix(
            lat: 10.0,
            lon: -40.0,
            altMsl: nil,
            accuracyM: 5.0,
            atMs: Int64(Date().timeIntervalSince1970 * 1000),
            mock: false
        )
        #expect(location.push(fix: fix) == .taken)
        _ = try await until(app, "scanning, placed by the phone") {
            $0.stage == .scanning && $0.scan.position.text == "pos (phone) ±5 m"
                && $0.scan.noticePosition == "pos ±5 m" && $0.scan.scansBluetooth
                && $0.scan.wifiSightings > 0
        }
        try app.send(intent: .scan(.stop))
        let stopped = try await until(app, "the summary") { $0.stage == .summary }
        let summary = try #require(stopped.scan.summary)
        #expect(summary.written > 0)
        #expect(summary.uniqueWifi > 0 && summary.wifiSightings > 0)
        #expect(summary.bluetooth != nil, "the capture was started with Bluetooth")
        #expect(summary.sources.isEmpty)
        let file = captures.appendingPathComponent(summary.file)
        #expect(FileManager.default.fileExists(atPath: file.path))
    } catch {
        _ = try? await within("shutdown") { await app.shutdown() }
        throw error
    }
    try await within("shutdown") { await app.shutdown() }
}
