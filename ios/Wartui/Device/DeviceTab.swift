import SwiftUI
import WartuiCore

/// The Device tab: finding a device, connecting to it, and the device, its nodes and its GPS
/// receiver, by the core's stage.
///
/// A connected device's screen and a node's card are the two columns of a split view: side by side
/// at a regular width, and the card pushed over the screen at a compact one.
struct DeviceTab: View {
  let stage: Stage
  let link: TextLine
  let notice: Notice?
  let device: DeviceModel
  let settings: SettingsModel
  let opening: DeviceOpening
  /// Whether this tab is the one selected.
  let isInFront: Bool
  let send: (DeviceIntent) -> Void
  let sendSettings: (SettingsIntent) -> Void

  @Environment(\.scenePhase) private var scenePhase
  @Environment(\.horizontalSizeClass) private var sizeClass
  @State private var sky: SkyWatch
  @State private var choice: NodeChoice
  @State private var areSettingsOpen: Bool

  init(
    stage: Stage, link: TextLine, notice: Notice?, device: DeviceModel, settings: SettingsModel,
    opening: DeviceOpening = DeviceOpening(), isInFront: Bool,
    send: @escaping (DeviceIntent) -> Void, sendSettings: @escaping (SettingsIntent) -> Void
  ) {
    self.stage = stage
    self.link = link
    self.notice = notice
    self.device = device
    self.settings = settings
    self.opening = opening
    self.isInFront = isInFront
    self.send = send
    self.sendSettings = sendSettings
    _sky = State(initialValue: SkyWatch(isOpen: opening.isSkyOpen))
    _choice = State(initialValue: NodeChoice(slot: opening.node))
    _areSettingsOpen = State(initialValue: opening.hasSettingsOpen)
  }

  var body: some View {
    Group {
      if DevicePhase(stage) == .connected { columns } else { screen }
    }
    .onChange(of: device.nodes.map(\.slot)) { choice.keep(among: device.nodes) }
    .onChange(of: device.bridge == nil) { _, isGone in
      if isGone { areSettingsOpen = false }
    }
    // Here and not on a column, which a window's width or a node's page can take off the screen.
    .sheet(isPresented: $areSettingsOpen) {
      DeviceSettingsSheet(
        settings: settings, device: device.bridge, notice: shownNotice,
        isForgetAsked: opening.isForgetAsked, send: sendSettings,
        forgetPairings: { send(.forgetPairings) })
    }
  }

  private var columns: some View {
    let node = choice.node(among: device.nodes)
    return NavigationSplitView(
      columnVisibility: .constant(.all), preferredCompactColumn: compactColumn
    ) {
      screen
        .onAppear { updateSky { $0.isScreenShown = true } }
        .onDisappear { updateSky { $0.isScreenShown = false } }
        .onChange(of: scenePhase) { updateSky() }
        .onChange(of: isInFront) { updateSky() }
        .onChange(of: device.receiver == nil) { updateSky() }
        // Its prompt heads it, and the system's sidebar button would hide it.
        .toolbarVisibility(.hidden, for: .navigationBar)
        .toolbar(removing: .sidebarToggle)
        .navigationSplitViewColumnWidth(Layout.deviceColumnWidth)
    } detail: {
      if let node {
        // At a regular width the device's screen, beside it, has the notice.
        NodeScreen(node: node, notice: sizeClass == .regular ? nil : shownNotice, send: send)
      } else {
        ContentUnavailableView { EmptyTitle("tap a node") }.screenGround()
      }
    }
    .navigationSplitViewStyle(.balanced)
    .sharedGround()
  }

  /// The column a compact width shows: a node's page while one is open. Back closes the node.
  private var compactColumn: Binding<NavigationSplitViewColumn> {
    Binding(
      get: { choice.node(among: device.nodes) == nil ? .sidebar : .detail },
      set: { if $0 == .sidebar { choice.slot = nil } })
  }

  private var shownNotice: Notice? { notice.flatMap(device.shown) }

  /// The tab's own screen, which is all of it until a device is connected.
  private var screen: some View {
    let phase = DevicePhase(stage)
    return ActionScreen(link, notice: shownNotice) {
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
  }

  @ViewBuilder private var connected: some View {
    if let card = device.bridge {
      DeviceCard(card: card) { areSettingsOpen = true }
    }
    NodeTilesCard(line: device.nodesLine, places: device.places, chosen: choice.slot) {
      choice.slot = $0
    }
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
    next.isTabInFront = isInFront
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
