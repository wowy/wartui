import SwiftUI
import WartuiCore

/// The device's GPS receiver: its fix, its solution and, once opened, the satellites it sees.
struct GPSReceiverCard: View {
  let receiver: ReceiverCard
  @Binding var isSkyOpen: Bool

  var body: some View {
    GroupBox("QWIIC GPS receiver") {
      VStack(alignment: .leading, spacing: 8) {
        TonedText(receiver.status)
        ForEach(Array(pairs.enumerated()), id: \.offset) { _, pair in DeviceLines(lines: pair) }
      }
      DisclosureGroup(isExpanded: $isSkyOpen) {
        VStack(spacing: 8) {
          ForEach(receiver.sky, id: \.name) { SatelliteRow(satellite: $0) }
        }
      } label: {
        // The group adds its own margin, which brings the row to 44 points.
        Text("satellites").frame(minHeight: 36)
      }
    }
    .groupBoxStyle(.glassCard)
  }

  /// The solution two lines at a time, as many as share a row on a phone.
  private var pairs: [[TextLine]] {
    let lines = receiver.solution
    return stride(from: 0, to: lines.count, by: 2).map { Array(lines[$0...].prefix(2)) }
  }
}

/// A satellite, how well it is heard, and whether the fix uses it.
private struct SatelliteRow: View {
  let satellite: SkyRow

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack(spacing: 16) {
        name
        Spacer(minLength: 0)
        signal
        // Its room is kept where it is not said, so the signals line up.
        used.opacity(satellite.used ? 1 : 0).accessibilityHidden(!satellite.used)
      }
      VStack(alignment: .leading, spacing: 0) {
        name
        signal
        if satellite.used { used }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
    .accessibilityElement(children: .combine)
  }

  private var name: some View { Text(verbatim: satellite.name) }

  @ViewBuilder private var signal: some View {
    if let snr = satellite.snr {
      Text("\(Int(snr)) dB-Hz").monospacedDigit()
    } else {
      Text("not tracked").foregroundStyle(.textSecondary)
    }
  }

  private var used: some View { Text("used").foregroundStyle(.ok) }
}

nonisolated extension SkyRow {
  /// `GPS 12`, which no other satellite is called.
  fileprivate var name: String { "\(system) \(prn)" }
}

#if DEBUG
  #Preview {
    @Previewable @State var isSkyOpen = true
    if let receiver = SampleModel.connectedSky.device.receiver {
      GPSReceiverCard(receiver: receiver, isSkyOpen: $isSkyOpen)
        .padding()
        .themeFont(.body)
        .foregroundStyle(.text)
        .screenGround()
        .tint(.wifi)
    }
  }
#endif
