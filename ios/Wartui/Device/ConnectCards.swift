import SwiftUI
import WartuiCore

/// The devices set up on this phone. A tap on one connects to it.
struct PairedDevicesCard: View {
  let connect: ConnectModel
  let send: (DeviceIntent) -> Void

  var body: some View {
    GroupBox("paired devices") {
      // The rows' own height spaces them.
      VStack(spacing: 0) {
        ForEach(connect.nearby, id: \.key) { device in
          Button {
            send(device.connect)
          } label: {
            PairedDeviceLabel(device: device)
          }
        }
      }
      .buttonStyle(.borderless)
      .disabled(connect.isLocked)
    }
    .groupBoxStyle(.glassCard)
  }
}

/// A device's name, and whether it is the one last used.
private struct PairedDeviceLabel: View {
  let device: NearbyBridge

  @Environment(\.isEnabled) private var isEnabled

  var body: some View {
    ViewThatFits(in: .horizontal) {
      HStack {
        name
        Spacer(minLength: 16)
        mark
      }
      VStack(alignment: .leading, spacing: 4) {
        name
        mark
      }
    }
    // What sets a row apart from the next once large text fills its height.
    .padding(.vertical, 8)
    .frame(maxWidth: .infinity, minHeight: 44, alignment: .leading)
    .contentShape(.rect)
  }

  /// In the app's tint, as the system draws a row that is a button. The screen sets a color over the
  /// button's own, so the name also says when the row takes no tap.
  private var name: some View {
    Text(verbatim: device.name).foregroundStyle(isEnabled ? .wifi : .textTertiary)
  }

  @ViewBuilder private var mark: some View {
    if device.remembered { Text("last used").foregroundStyle(.textSecondary) }
  }
}

/// A connect under way: its steps, newest last. They say it is connecting, so the card has no title.
struct ConnectingCard: View {
  let progress: [TextLine]

  var body: some View {
    GroupBox { ToneLines(lines: progress) }.groupBoxStyle(.glassCard)
  }
}

/// Why the last search or connect failed, what to do, and TRY AGAIN where that helps.
struct ProblemCard: View {
  let problem: Problem
  let isLocked: Bool
  let send: (DeviceIntent) -> Void

  var body: some View {
    GroupBox("not connected") {
      ToneLines(lines: [problem.line] + problem.detail)
      if let retry = problem.retry {
        Button("TRY AGAIN") { send(retry) }
          .buttonStyle(.action(.start))
          .disabled(isLocked)
          .cardAction()
      }
    }
    .groupBoxStyle(.glassCard)
  }
}

private struct ToneLines: View {
  let lines: [TextLine]

  var body: some View {
    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in TonedText(line) }
  }
}

#if DEBUG
  #Preview {
    GlassEffectContainer {
      VStack(spacing: 12) {
        PairedDevicesCard(connect: SampleModel.paired.device.connect) { _ in }
        ConnectingCard(progress: SampleModel.connecting.device.connect.progress)
        if let problem = SampleModel.problem.device.connect.problem {
          ProblemCard(problem: problem, isLocked: false) { _ in }
        }
      }
    }
    .padding()
    .themeFont(.body)
    .foregroundStyle(.text)
    .screenGround()
    .tint(.wifi)
  }
#endif
