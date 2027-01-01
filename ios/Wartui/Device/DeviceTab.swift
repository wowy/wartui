import SwiftUI
import WartuiCore

/// The Device tab: finding a device, connecting to it, and the device, its nodes and its GPS
/// receiver, by the core's stage.
struct DeviceTab: View {
  let stage: Stage
  let link: TextLine
  let notice: Notice?
  let device: DeviceModel
  let send: (DeviceIntent) -> Void

  @Environment(\.scenePhase) private var scenePhase
  @State private var sky: SkyWatch

  /// `isSkyOpen` opens the satellites at once, for a fixture.
  init(
    stage: Stage, link: TextLine, notice: Notice?, device: DeviceModel, isSkyOpen: Bool = false,
    send: @escaping (DeviceIntent) -> Void
  ) {
    self.stage = stage
    self.link = link
    self.notice = notice
    self.device = device
    self.send = send
    _sky = State(initialValue: SkyWatch(isOpen: isSkyOpen))
  }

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
        connected
      }
    } actions: {
      ForEach(DeviceAction.shown(in: phase), id: \.self) { action in
        DeviceButton(action: action, device: device, send: send)
      }
    }
    .onAppear { updateSky { $0.isTabShown = true } }
    .onDisappear { updateSky { $0.isTabShown = false } }
    .onChange(of: scenePhase) { updateSky() }
    .onChange(of: device.receiver == nil) { updateSky() }
  }

  @ViewBuilder private var connected: some View {
    if let card = device.bridge { DeviceCard(card: card) }
    NodeTilesCard(line: device.nodesLine, places: device.places) { _ in }
    if let receiver = device.receiver {
      GPSReceiverCard(
        receiver: receiver,
        isSkyOpen: Binding(get: { sky.isOpen }, set: { open in updateSky { $0.isOpen = open } }))
    }
    ForEach(Array((device.faults + device.notes).enumerated()), id: \.offset) { _, line in
      TonedText(line)
    }
  }

  /// Makes `change` and tells the core where that brings the satellites on screen or takes them off.
  private func updateSky(_ change: (inout SkyWatch) -> Void = { _ in }) {
    var next = sky
    change(&next)
    let intent = next.report(
      hasReceiver: device.receiver != nil, isForeground: scenePhase != .background)
    sky = next
    if let intent { send(intent) }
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
    if action.isGreen(in: device) {
      button.buttonStyle(.action(.start))
    } else {
      button.buttonStyle(.secondaryAction)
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
