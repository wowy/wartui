import AccessorySetupKit
import CoreBluetooth
import Foundation
import Synchronization
import Testing
import UIKit
import WartuiCore

@testable import Wartui

/// What the driver's picker is built from: the Info.plist, the system's session, the labels, the
/// octets kept and the wait for a scene.
@Suite(.timeLimit(.minutes(1)))
struct AccessorySetupTests {
  /// iOS shows no picker for a service the Info.plist leaves out.
  @Test func `Info.plist lists the binding's service and pairing UUIDs`() throws {
    let info = try #require(Bundle.main.infoDictionary)
    let services = try #require(info["NSAccessorySetupBluetoothServices"] as? [String])

    #expect(
      Set(services.map { $0.uppercased() }) == [
        linkUuids().service.uppercased(), String(format: "%04X", pairingUuid()),
      ])
    #expect(info["NSAccessorySetupKitSupports"] as? [String] == ["Bluetooth"])
  }

  @Test func `picker matches the pairing UUID alone and pairs`() {
    let descriptor = SystemAccessorySession.pickerItem(pairingId: pairingUuid()).descriptor

    #expect(descriptor.bluetoothServiceUUID == CBUUID(string: "5750"))
    #expect(descriptor.bluetoothNameSubstring == nil)
    #expect(descriptor.bluetoothCompanyIdentifier.rawValue == 0)
    #expect(descriptor.supportedOptions == .bluetoothPairingLE)
  }

  @Test func `picker hands the app each device it finds, for the default time`() {
    let settings = SystemAccessorySession.pickerSettings

    #expect(settings.options == .filterDiscoveryResults)
    #expect(settings.discoveryTimeout == ASPickerDisplaySettings.default.discoveryTimeout)
  }

  // MARK: The advertisement

  /// The keys are UUIDs, and one entry of another type hides none of the others.
  @Test func `service data is read entry by entry`() {
    let entries: [AnyHashable: Any] = [
      CBUUID(string: "5754"): Data([0x44, 0xC0]), CBUUID(string: "180F"): 87,
      "5750": Data([0x01]),
    ]

    let serviceData = ServiceData.read([CBAdvertisementDataServiceDataKey: entries])

    #expect(serviceData == ["5754": Data([0x44, 0xC0])])
  }

  @Test func `service data is empty when none is advertised`() {
    #expect(ServiceData.read([CBAdvertisementDataLocalNameKey: "wartui 44:C0"]).isEmpty)
  }

  // MARK: The picker's image

  @Test(arguments: [
    (CGSize(width: 50, height: 25), CGRect(x: 0, y: 25, width: 100, height: 50)),
    (CGSize(width: 40, height: 80), CGRect(x: 25, y: 0, width: 50, height: 100)),
  ])
  func `product image keeps the symbol's aspect ratio`(symbol: CGSize, drawn: CGRect) {
    let bounds = CGRect(x: 0, y: 0, width: 100, height: 100)

    #expect(SystemAccessorySession.fitting(symbol, in: bounds) == drawn)
  }

  #if targetEnvironment(simulator)
    /// A simulator has no accessory setup, and says so on the main queue rather than the driver's.
    @Test func `driver answers no adapter over the system's session in a simulator`() async {
      let radio = RecordingRadio()
      let driver = BluetoothDriver(
        session: SystemAccessorySession(), ids: AccessoryIds(suite: "test.\(UUID().uuidString)"),
        scenes: FakeScenes(), log: RecordingLog())
      driver.attach(radio)

      driver.pick(request: 1, again: nil)

      let error = RadioError(kind: .noAdapter, text: "activating the accessory session failed")
      #expect(await radio.nextAnswer() == .init(request: 1, outcome: .failed(error: error)))
    }
  #endif

  @Test(arguments: [
    (Data([0x44, 0xC0]), "wartui 44:C0"), (Data([0x0A, 0x00]), "wartui 0A:00"),
  ])
  func `label names a device by its octets`(octets: Data, label: String) {
    #expect(DeviceLabel.name(octets) == label)
  }

  @Test func `accessory ids give back and drop what was saved, each by its identifier`() {
    let suite = "test.\(UUID().uuidString)"
    defer { UserDefaults(suiteName: suite)?.removePersistentDomain(forName: suite) }
    let (first, second) = (UUID(), UUID())
    AccessoryIds(suite: suite).save(Data([0x44, 0xC0]), for: first)
    AccessoryIds(suite: suite).save(Data([0x96, 0xC4]), for: second)

    AccessoryIds(suite: suite).remove(first)

    #expect(AccessoryIds(suite: suite).octets(for: first) == nil)
    #expect(AccessoryIds(suite: suite).octets(for: second) == Data([0x96, 0xC4]))
  }

  // MARK: The wait for a scene

  @Test func `scenes return at once when one is active`() async {
    await ConnectedScenes(center: NotificationCenter()) { true }.waitUntilActive()
  }

  /// The scene turns active after the check has looked and before the wait begins.
  @Test func `scenes return when one turns active during the check`() async {
    let center = NotificationCenter()

    await ConnectedScenes(center: center) {
      center.post(name: UIScene.didActivateNotification, object: nil)
      return false
    }.waitUntilActive()
  }

  @Test func `scenes wait until one turns active`() async {
    let center = NotificationCenter()
    let checks = AsyncStream.makeStream(of: Void.self)
    let hasReturned = Mutex(false)

    await withTaskGroup(of: Void.self) { group in
      group.addTask {
        await ConnectedScenes(center: center) {
          checks.continuation.yield()
          return false
        }.waitUntilActive()
        hasReturned.withLock { $0 = true }
      }
      for await _ in checks.stream { break }
      // The check and the start of the wait are one step on the main actor.
      await MainActor.run {}
      #expect(!hasReturned.withLock { $0 })
      center.post(name: UIScene.didActivateNotification, object: nil)
    }

    #expect(hasReturned.withLock { $0 })
  }
}
