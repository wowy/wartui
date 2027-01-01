import Foundation
import Testing
import WartuiCore

@testable import Wartui

struct ScanTextTests {
  @Test(arguments: [
    (UInt64(0), "~0", "about 0"), (318, "~318", "about 318"), (1204, "~1,204", "about 1,204"),
  ])
  func `unique count is written and spoken as an estimate`(
    count: UInt64, written: String, spoken: String
  ) {
    #expect(UniqueCount.text(count) == written)
    #expect(UniqueCount.spoken(count) == spoken)
  }

  @Test(arguments: [
    (UInt64(0), "0:00:00"), (59, "0:00:59"), (2537, "0:42:17"), (3723, "1:02:03"),
    (360_000, "100:00:00"),
  ])
  func `clock reads hours, minutes and seconds`(seconds: UInt64, clock: String) {
    #expect(ScanText.clock(seconds) == clock)
  }

  @Test func `band names follow the chart's own band starts`() {
    let chart = [(1, true), (6, false), (36, true), (40, false), (100, true), (149, true)]
      .map { ChannelBar(channel: $0.0, sightings: 0, startsBand: $0.1, guide: false) }

    #expect(ScanText.bandNames(of: chart) == ["2.4", "5 GHz", "5 GHz", "5 GHz"])
    #expect(ScanText.bandNames(of: []).isEmpty)
  }
}

struct BandTests {
  /// With a 6 GHz total, which the core never sends the app.
  private let totals = WifiBandTotals(ghz24: 1, ghz5: 3, ghz6: 4)

  @Test func `totals leave the 6 GHz band out when it has a count`() {
    #expect(
      BandTotal.drawn(from: totals) == [
        BandTotal(name: "2.4 GHz", unique: 1), BandTotal(name: "5 GHz", unique: 3),
      ])
  }

  @Test func `shares are each drawn band's part of their totals`() {
    let shares = BandShare.shares(of: totals)

    #expect(shares.map(\.share) == [0.25, 0.75])
    #expect(shares.map(\.id) == [0, 1])
  }

  @Test func `shares are all zero when no network was heard`() {
    let shares = BandShare.shares(of: WifiBandTotals(ghz24: 0, ghz5: 0, ghz6: 0))

    #expect(shares.map(\.share) == [0, 0])
  }
}

struct NodePipTests {
  private func mark(_ tile: UInt8, _ tone: Tone = .ok) -> NodeMark {
    NodeMark(tile: tile, label: "N\(tile + 1)", tone: tone)
  }

  @Test(arguments: [UInt8(10), 14])
  func `pips are one for each slot when the carrier is full`(slots: UInt8) {
    let pips = NodePip.row(slots: slots, nodes: (0..<slots).map { mark($0) })

    #expect(pips == (0..<Int(slots)).map { NodePip(id: $0, tone: .ok) })
  }

  @Test func `pip is empty where a slot has no node`() {
    let pips = NodePip.row(slots: 6, nodes: [mark(4, .warning), mark(0), mark(2)])

    #expect(pips.map(\.tone) == [.ok, nil, .ok, nil, .warning, nil])
  }

  @Test func `pips are one for each node when there is no carrier`() {
    let pips = NodePip.row(slots: 0, nodes: [mark(3), mark(3, .hint)])

    #expect(pips == [NodePip(id: 0, tone: .ok), NodePip(id: 1, tone: .hint)])
    #expect(NodePip.row(slots: 0, nodes: []).isEmpty)
  }
}

struct SummaryRowTests {
  private let summary = SummaryModel(
    file: "example.db", written: 55_116, dropped: 2, reason: nil, elapsedS: 2537,
    uniqueWifi: 1204, uniqueWifiByBand: WifiBandTotals(ghz24: 412, ghz5: 1655, ghz6: 9),
    wifiSightings: 48_912, bluetooth: BluetoothTotals(unique: 318, sightings: 6204), sources: [])

  private func shown(_ summary: SummaryModel) -> [String] {
    SummaryRow.rows(of: summary).map { "\($0.label): \($0.value)" }
  }

  @Test func `rows mark the unique counts alone as estimates`() {
    #expect(
      shown(summary) == [
        "2.4 GHz: ~412", "5 GHz: ~1,655", "time: 0:42:17", "Wi-Fi sightings: 48,912",
        "BLE sightings: 6,204", "file: example.db", "rows written: 55,116", "rows dropped: 2",
      ])
    #expect(SummaryRow.rows(of: summary).first?.spoken == "about 412")
  }

  @Test func `rows leave Bluetooth out when the capture scanned Wi-Fi alone`() {
    var summary = summary
    summary.bluetooth = nil

    #expect(!shown(summary).contains { $0.hasPrefix("BLE sightings") })
  }

  @Test func `rows keep a phone receiver's line and its tone`() {
    var summary = summary
    summary.sources = [
      SourceTotal(name: "example", line: TextLine(text: "0 sightings", tone: .warning))
    ]

    #expect(
      SummaryRow.rows(of: summary).contains(
        SummaryRow(label: "example", value: "0 sightings", tone: .warning)))
  }
}

struct ScanActionTests {
  private let first = TextLine(text: "first", tone: .warning)
  private let second = TextLine(text: "second", tone: .warning)

  @Test(arguments: [
    (Stage.noBridge, [ScanAction.startWifi, .startWifiBluetooth]),
    (.connecting, [.startWifi, .startWifiBluetooth]),
    (.idle, [.startWifi, .startWifiBluetooth]),
    (.updating, [.startWifi, .startWifiBluetooth]),
    (.waitingForFix, [.startWithoutFix, .stop]),
    (.scanning, [.stop]),
    (.stopping, []),
    (.summary, [.done]),
  ])
  func `stage shows its own buttons`(stage: Stage, actions: [ScanAction]) {
    #expect(ScanAction.shown(at: stage) == actions)
  }

  @Test(arguments: [
    (ScanAction.startWifi, false), (.startWifiBluetooth, false), (.startWithoutFix, false),
    (.stop, true), (.done, false),
  ])
  func `action asks first only when it ends a capture`(action: ScanAction, asks: Bool) {
    #expect(action.asksFirst == asks)
  }

  @Test func `lock holds only the START it names`() {
    let locks = StartLock(wifi: nil, wifiBluetooth: second)

    #expect(ScanAction.startWifi.lock(in: locks) == nil)
    #expect(ScanAction.startWifiBluetooth.lock(in: locks) == second)
  }

  @Test(arguments: [ScanAction.startWithoutFix, .stop, .done])
  func `lock never holds a button that starts no capture`(action: ScanAction) {
    #expect(action.lock(in: StartLock(wifi: first, wifiBluetooth: second)) == nil)
  }

  @Test func `reason stands under each START when the two differ`() {
    let locks = StartLock(wifi: first, wifiBluetooth: second)

    #expect(ScanAction.startWifi.reason(in: locks) == first)
    #expect(ScanAction.startWifiBluetooth.reason(in: locks) == second)
  }

  @Test func `reason stands once when both STARTs share it`() {
    let locks = StartLock(wifi: first, wifiBluetooth: first)

    #expect(ScanAction.startWifi.lock(in: locks) == first)
    #expect(ScanAction.startWifi.reason(in: locks) == nil)
    #expect(ScanAction.startWifiBluetooth.reason(in: locks) == first)
  }
}

// A Release build has no fake core.
@MainActor
struct ScanPromptTests {
  private let headline = TextLine(text: "scan wifi", tone: .ok)
  private let down = TextLine(text: "link down: the Bluetooth connection dropped", tone: .fault)

  @Test(arguments: [Stage.idle, .waitingForFix, .scanning])
  func `scan tab says the link is down while the device is away`(stage: Stage) {
    let link = LinkModel(kind: .bluetooth, up: false, line: down)

    #expect(link.prompt(over: headline, at: stage) == down)
  }

  @Test(arguments: [Stage.noBridge, .connecting, .updating, .stopping, .summary])
  func `scan tab keeps its own line when no scan needs the device`(stage: Stage) {
    let link = LinkModel(kind: .bluetooth, up: false, line: down)

    #expect(link.prompt(over: headline, at: stage) == headline)
  }

  @Test func `scan tab keeps its own line when the link is up or there is no device`() {
    let up = LinkModel(kind: .bluetooth, up: true, line: TextLine(text: "44:C0 up", tone: .ok))
    let none = LinkModel(kind: nil, up: false, line: TextLine(text: "no device", tone: .hint))

    #expect(up.prompt(over: headline, at: .scanning) == headline)
    #expect(none.prompt(over: headline, at: .scanning) == headline)
  }
}

#if DEBUG
  @MainActor
  struct CaptureIntentTests {
    private let core = FakeAppCore(SampleModel.idle)

    @Test(arguments: [
      (ScanAction.startWifi, ScanIntent.start(bluetooth: false, utcOffsetS: -21_600)),
      (.startWifiBluetooth, .start(bluetooth: true, utcOffsetS: -21_600)),
      (.startWithoutFix, .startWithoutFix),
      (.stop, .stop),
      (.done, .dismissSummary),
    ])
    func `button sends its intent to the core`(action: ScanAction, intent: ScanIntent) {
      AppStore(core: core).send(.scan(action.intent(utcOffsetS: -21_600)))

      #expect(core.sent == [.scan(intent)])
    }
  }
#endif
