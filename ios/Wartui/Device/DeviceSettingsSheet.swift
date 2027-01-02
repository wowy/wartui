import SwiftUI
import WartuiCore

extension EnvironmentValues {
  /// Whether this is an iPhone or an iPad, as the core was told at launch.
  @Entry var hostForm = HostForm.phone
}

/// The device's settings, its SD card and its pairings.
///
/// The core holds what is staged, so a change waits for APPLY or DISCARD, and the sheet closes only
/// once nothing does.
struct DeviceSettingsSheet: View {
  let settings: SettingsModel
  /// The device, or nil while the sheet of one that went slides away.
  let device: BridgeCard?
  /// The core's notice, since the sheet covers the tab's.
  let notice: Notice?
  let send: (SettingsIntent) -> Void
  let forgetPairings: () -> Void

  @Environment(\.dismiss) private var dismiss
  @State private var isForgetAsked: Bool
  /// What the alert asks, as it read at the tap: the core words it by the link, which can go
  /// meanwhile.
  @State private var forgetQuestion: ForgetQuestion?

  /// `isForgetAsked` asks FORGET ALL PAIRINGS at once, for a fixture.
  init(
    settings: SettingsModel, device: BridgeCard?, notice: Notice?, isForgetAsked: Bool = false,
    send: @escaping (SettingsIntent) -> Void, forgetPairings: @escaping () -> Void
  ) {
    self.settings = settings
    self.device = device
    self.notice = notice
    self.send = send
    self.forgetPairings = forgetPairings
    _isForgetAsked = State(initialValue: isForgetAsked)
    _forgetQuestion = State(initialValue: isForgetAsked ? device.map(ForgetQuestion.init) : nil)
  }

  var body: some View {
    NavigationStack {
      Form {
        Section {
          ForEach(settings.deviceRows, id: \.row) { SettingRow(card: $0, send: send) }
        }
        if let sd = settings.sd {
          Section {
            TonedText(sd)
            Button("FORMAT SD CARD") { send(.formatSd) }
              .tint(.fault)
              .disabled(!settings.canFormatSd)
          }
        }
        if let device {
          PairingSections(card: device) {
            forgetQuestion = ForgetQuestion(device)
            isForgetAsked = true
          }
        }
      }
      .listSectionSpacing(.compact)
      // Pinned, since APPLY can be tapped with the form scrolled down.
      .safeAreaBar(edge: .top) {
        if let notice {
          TonedText(notice.line)
            // In line with the rows' text.
            .padding(.horizontal, Layout.screenMargin(for: .compact) + Layout.cardPadding)
            .padding(.vertical, 8)
            .frame(maxWidth: .infinity, alignment: .leading)
        }
      }
      .themeFont(.body)
      // Here and not on its button, which a form takes away as it scrolls off the screen.
      .alert(
        Text(verbatim: forgetQuestion?.title ?? ""), isPresented: $isForgetAsked,
        presenting: forgetQuestion
      ) { _ in
        Button("yes", role: .destructive, action: forgetPairings)
        Button("no", role: .cancel) {}
      } message: { question in
        Text(verbatim: question.message)
      }
      .navigationTitle("device settings")
      .navigationBarTitleDisplayMode(.inline)
      .toolbar { bar }
    }
    .interactiveDismissDisabled(settings.bar == .discardAndApply)
    .alert(
      Text(verbatim: settings.sdFormat?.line.text ?? ""), isPresented: isFormatAsked,
      presenting: settings.sdFormat
    ) { question in
      Button("yes", role: .destructive) { send(.confirmFormatSd(ticket: question.ticket)) }
      Button("no", role: .cancel) { send(.cancelFormatSd) }
    }
  }

  @ToolbarContentBuilder private var bar: some ToolbarContent {
    switch settings.bar {
    case .done:
      ToolbarItem(placement: .confirmationAction) {
        Button("DONE") { dismiss() }
      }
    case .discardAndApply:
      ToolbarItem(placement: .cancellationAction) {
        Button("DISCARD") { send(.discard) }.tint(.text)
      }
      ToolbarItem(placement: .confirmationAction) {
        Button("APPLY") { send(.apply) }
          .buttonStyle(.glassProminent)
          // The system's own label is white, which the tint is not dark enough for.
          .foregroundStyle(.ground)
      }
    }
  }

  /// The core holds the question, and each button tells it the answer. SwiftUI writes false here on
  /// a yes too, and a cancel sent from it could arrive first and drop the yes's ticket.
  private var isFormatAsked: Binding<Bool> {
    Binding(get: { settings.sdFormat != nil }, set: { _ in })
  }
}

/// One of the device's rows, by the kind the core gives it. A locked one shows why in its value's
/// place.
private struct SettingRow: View {
  let card: RowCard
  let send: (SettingsIntent) -> Void

  var body: some View {
    Group {
      switch card.kind {
      case .stepper:
        let value = card.lock ?? card.value
        Stepper(
          label: {
            LabeledContent {
              // Silent here and the control's value below, so VoiceOver reads the new one after a
              // step. A stepper's label takes in text that is only hidden from accessibility.
              TonedText(value).accessibilityLabel(Text(verbatim: ""))
            } label: {
              label
            }
            .labeledContentStyle(.valueRow)
          },
          onIncrement: card.step(by: 1, send: send), onDecrement: card.step(by: -1, send: send)
        )
        .accessibilityValue(Text(verbatim: value.text))
      case .switch(let isOn):
        Toggle(isOn: Binding(get: { isOn }, set: { _ in card.step(by: 1, send: send)?() })) {
          if let lock = card.lock {
            LabeledContent(content: { TonedText(lock) }, label: { label })
              .labeledContentStyle(.valueRow)
          } else {
            label
          }
        }
      }
    }
    .disabled(card.lock != nil)
  }

  private var label: some View {
    VStack(alignment: .leading, spacing: 4) {
      if let name = card.row.deviceLabel { Text(name).foregroundStyle(.text) }
      if let note = card.note { TonedText(note) }
    }
  }
}

/// How many pairings the device holds, and the way to forget them all, which asks first.
private struct PairingSections: View {
  let card: BridgeCard
  let askToForget: () -> Void

  @Environment(\.hostForm) private var form

  var body: some View {
    Section {
      TonedText(card.bonds)
    } footer: {
      SectionFooter(form.pairingFooter)
    }
    Section {
      Button("FORGET ALL PAIRINGS", action: askToForget)
        .tint(.fault)
        .disabled(card.forgetLock != nil)
    } footer: {
      if let lock = card.forgetLock { TonedText(lock) } else { SectionFooter(form.forgetFooter) }
    }
  }
}

private struct SectionFooter: View {
  let text: LocalizedStringResource

  init(_ text: LocalizedStringResource) {
    self.text = text
  }

  var body: some View {
    Text(text).themeFont(.body).foregroundStyle(.textSecondary)
  }
}

#if DEBUG
  #Preview {
    let model = SampleModel.settingsChanged
    Color.clear.screenGround().sheet(isPresented: .constant(true)) {
      DeviceSettingsSheet(
        settings: model.settings, device: model.device.bridge, notice: nil, send: { _ in },
        forgetPairings: {})
    }
    .preferredColorScheme(.dark)
    .tint(.wifi)
    .fontDesign(.monospaced)
  }
#endif
