import SwiftUI
import WartuiCore

/// The Device tab: finding a device, connecting to it, and the device's card, by the core's stage.
struct DeviceTab: View {
  let stage: Stage
  let link: TextLine
  let notice: Notice?
  let device: DeviceModel
  let send: (DeviceIntent) -> Void

  var body: some View {
    let phase = DevicePhase(stage)
    ActionScreen(link, notice: notice.flatMap(device.shown)) {
      switch phase {
      case .noDevice:
        problem
        if !device.connect.nearby.isEmpty {
          PairedDevicesCard(connect: device.connect, send: send)
        }
      case .connecting:
        ConnectingCard(progress: device.connect.progress)
        problem
      case .connected:
        if let card = device.bridge { DeviceCard(card: card) }
      }
    } actions: {
      ForEach(DeviceAction.shown(in: phase), id: \.self) { action in
        DeviceButton(action: action, device: device, send: send)
      }
    }
  }

  @ViewBuilder private var problem: some View {
    if let problem = device.connect.problem {
      ProblemCard(problem: problem, isLocked: device.connect.isLocked, send: send)
    }
  }
}

extension DeviceModel {
  /// The notice as this tab shows it: none where the problem on its card says the same. The other
  /// tabs have no such card, so they show every notice.
  func shown(_ notice: Notice) -> Notice? {
    notice.line.text == connect.problem?.line.text ? nil : notice
  }
}

/// One of the tab's buttons, with its hint under it. A tap that ends a capture asks first.
private struct DeviceButton: View {
  let action: DeviceAction
  let device: DeviceModel
  let send: (DeviceIntent) -> Void

  @State private var isAsking = false
  /// The line the alert asks, as it read at the tap: the core's goes when the capture ends, which
  /// one short of storage does by itself.
  @State private var question = ""

  var body: some View {
    VStack(alignment: .leading, spacing: 6) {
      styled
        .disabled(action.isLocked(in: device))
        .alert(Text(verbatim: question), isPresented: $isAsking) {
          Button("yes", role: .destructive) { send(action.intent) }
          Button("no", role: .cancel) {}
        }
      if let hint = action.hint(in: device) { TonedText(hint) }
    }
  }

  @ViewBuilder private var styled: some View {
    let button = Button(action.title(in: device), action: tap)
    switch action {
    case .findDevices: button.buttonStyle(.action(.start))
    case .simulate, .cancel, .disconnect: button.buttonStyle(.secondaryAction)
    }
  }

  private func tap() {
    if let line = action.question(in: device) {
      question = line.text
      isAsking = true
    } else {
      send(action.intent)
    }
  }
}
