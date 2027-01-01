import SwiftUI
import WartuiCore

/// The Scan tab: a capture from its start to its summary, by the core's stage.
struct ScanTab: View {
  let stage: Stage
  let link: LinkModel
  let notice: Notice?
  let scan: ScanModel
  let send: (ScanIntent) -> Void

  var body: some View {
    ActionScreen(link.prompt(over: scan.headline, at: stage), notice: notice) {
      if stage == .scanning, let elapsed = scan.elapsedS {
        Text(verbatim: ScanText.clock(elapsed)).monospacedDigit().chip()
      }
    } content: {
      content
    } actions: {
      ForEach(ScanAction.shown(at: stage), id: \.self) { action in
        ScanButton(action: action, locks: scan.startLock, send: send)
      }
    }
    .screenGround()
  }

  @ViewBuilder private var content: some View {
    switch stage {
    case .noBridge, .connecting:
      if let noDevice = scan.noDevice { TonedText(noDevice) }
    case .idle, .updating:
      TonedText(scan.position)
    case .waitingForFix:
      if let wait = scan.fixWait { FixWaitCard(wait: wait) }
      if let noDevice = scan.noDevice { TonedText(noDevice) }
    case .scanning, .stopping:
      RunningCards(scan: scan)
    case .summary:
      if let summary = scan.summary { SummaryCards(summary: summary) }
    }
  }
}

extension LinkModel {
  /// The Scan tab's first line at `stage`: `headline`, or the link's own line while the device the
  /// app holds is away, since a capture stays open then and records nothing from it. The core leaves
  /// the reason out of the tab's faults, for the line that says it.
  func prompt(over headline: TextLine, at stage: Stage) -> TextLine {
    guard kind != nil, !up else { return headline }
    switch stage {
    case .idle, .waitingForFix, .scanning: return line
    case .noBridge, .connecting, .updating, .stopping, .summary: return headline
    }
  }
}

/// One of the tab's buttons, with why it is locked under it. A tap that ends a capture asks first.
private struct ScanButton: View {
  let action: ScanAction
  let locks: StartLock
  let send: (ScanIntent) -> Void

  @State private var isConfirming = false

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      styled
        .disabled(action.lock(in: locks) != nil)
        .alert("Stop the capture?", isPresented: $isConfirming) {
          Button("yes", role: .destructive, action: sendIntent)
          Button("no", role: .cancel) {}
        } message: {
          Text("The last batch is written and the capture file closed.")
        }
      if let reason = action.reason(in: locks) { TonedText(reason) }
    }
  }

  @ViewBuilder private var styled: some View {
    let button = Button(action.title) {
      if action.asksFirst { isConfirming = true } else { sendIntent() }
    }
    switch action {
    case .startWifi, .startWifiBluetooth, .startWithoutFix: button.buttonStyle(.action(.start))
    case .stop: button.buttonStyle(.action(.stop))
    case .done: button.buttonStyle(.secondaryAction)
    }
  }

  private func sendIntent() {
    // Read at the tap: the operator may have crossed a time zone since the tab was drawn.
    send(action.intent(utcOffsetS: Int32(clamping: TimeZone.current.secondsFromGMT())))
  }
}

/// What the capture waits on, and for how long it has.
private struct FixWaitCard: View {
  let wait: FixWaitModel

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      TonedText(wait.line)
      Text("waited \(ScanText.clock(wait.waitedS))")
        .monospacedDigit()
        .foregroundStyle(.textSecondary)
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard()
  }
}

/// A running capture: the counts first and biggest, then the channels, the nodes and what to know.
private struct RunningCards: View {
  let scan: ScanModel
  /// The operator's choice of chart, which survives a launch.
  @AppStorage("channelsStyle") private var style = ChannelsStyle.glow

  var body: some View {
    CountsCard(
      wifi: scan.uniqueWifi,
      bluetooth: scan.scansBluetooth ? scan.uniqueBluetooth : nil,
      bands: scan.uniqueWifiByBand)
    ChannelsCard(bars: scan.chart, bandNames: ScanText.bandNames(of: scan.chart), style: $style)
    if let line = scan.nodesLine {
      NodesCard(line: line, pips: NodePip.row(slots: scan.slots, nodes: scan.nodes))
    }
    if let noDevice = scan.noDevice { TonedText(noDevice) }
    ForEach(Array((scan.faults + scan.notes).enumerated()), id: \.offset) { _, line in
      TonedText(line)
    }
  }
}
