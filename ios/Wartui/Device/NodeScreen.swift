import SwiftUI
import WartuiCore

/// A node's card and its POWER-CYCLE. Its label heads them where the width is regular. At a compact
/// one they are a page, and the page's navigation bar has the label.
struct NodeScreen: View {
  let node: NodeCard
  /// The core's notice, where no other screen beside this one shows it.
  let notice: Notice?
  let send: (DeviceIntent) -> Void

  @Environment(\.horizontalSizeClass) private var sizeClass
  @State private var isAsking = false

  var body: some View {
    ActionScreen(nil, notice: notice) {
      if sizeClass == .regular {
        Text(verbatim: node.label)
          .themeFont(.title)
          // As large as the prompt of the device's screen, beside it.
          .environment(\.horizontalSizeClass, .compact)
          .frame(maxWidth: .infinity)
          .accessibilityAddTraits(.isHeader)
      }
      GroupBox { ValueRows(rows: ValueRow.rows(of: node)) }.groupBoxStyle(.glassCard)
    } actions: {
      VStack(alignment: .leading, spacing: 6) {
        Button("POWER-CYCLE \(node.label)") { isAsking = true }
          .buttonStyle(.secondaryAction)
          .disabled(node.powerCycleLock != nil)
          .alert("Power-cycle \(node.label)?", isPresented: $isAsking) {
            Button("yes", role: .destructive) { send(.powerCycle(slot: node.slot)) }
            Button("no", role: .cancel) {}
          } message: {
            Text("It goes off for a second, then boots again.")
          }
        if let lock = node.powerCycleLock { TonedText(lock) }
      }
    }
  }
}

nonisolated extension ValueRow {
  /// A node's rows, in order. The core gives a temperature and a supply only where it has them.
  static func rows(of node: NodeCard) -> [ValueRow] {
    var rows = [
      ValueRow(String(localized: "status"), node.status),
      ValueRow(label: String(localized: "address"), value: node.tail),
      ValueRow(String(localized: "firmware"), node.firmware),
      ValueRow(String(localized: "scans"), node.share),
    ]
    if let temperature = node.temperature {
      rows.append(ValueRow(String(localized: "temperature"), temperature))
    }
    if let supply = node.supply { rows.append(ValueRow(String(localized: "supply"), supply)) }
    return rows + [
      ValueRow(String(localized: "sightings"), exact: node.sightings),
      ValueRow(String(localized: "batches lost"), exact: node.batchesLost),
    ]
  }
}

#if DEBUG
  #Preview {
    NavigationStack {
      NodeScreen(node: SampleModel.connected.device.nodes[3], notice: nil) { _ in }
        .screenGround()
    }
    .tint(.wifi)
  }
#endif
