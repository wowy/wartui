import SwiftUI
import WartuiCore

struct MapTab: View {
  var body: some View {
    ContentUnavailableView {
      EmptyTitle("No position yet")
    }
  }
}

/// The captures' empty state, or why the core could not read them. It draws nothing until the core
/// has read them once.
struct CapturesTab: View {
  let captures: CapturesModel
  let refresh: () -> Void
  let openScan: () -> Void

  var body: some View {
    Group {
      if let error = captures.error {
        TonedText(error)
      } else if captures.loaded, captures.rows.isEmpty {
        ContentUnavailableView {
          EmptyTitle("no captures yet")
        } actions: {
          Button("OPEN SCAN", action: openScan).buttonStyle(.secondaryAction)
        }
      } else {
        Color.clear
      }
    }
    // The core reads them only when asked, and each visit to the tab asks.
    .onAppear(perform: refresh)
  }
}

/// The Settings tab: what is wrong with the stored settings, when something is, and this build.
struct SettingsTab: View {
  let settings: SettingsModel
  let build: BuildInfo
  let send: (SettingsIntent) -> Void

  @Environment(\.horizontalSizeClass) private var sizeClass

  var body: some View {
    ScrollView {
      GlassEffectContainer {
        VStack(spacing: Layout.cardGap(for: sizeClass)) {
          if !settings.faults.isEmpty || settings.excludedLock != nil {
            FaultsCard(settings: settings) { send(.startNewExcluded) }
          }
          about
        }
      }
    }
    .alert(
      "Start a new list?", isPresented: isAsking, presenting: settings.newExcluded
    ) { question in
      Button("yes", role: .destructive) { send(.confirmNewExcluded(ticket: question.ticket)) }
      Button("no", role: .cancel) { send(.cancelNewExcluded) }
    } message: { question in
      Text(verbatim: question.line.text)
    }
  }

  /// The core holds the question, and each button tells it the answer. SwiftUI writes false here on
  /// a yes too, and a cancel sent from it could arrive first and drop the yes's ticket.
  private var isAsking: Binding<Bool> {
    Binding(get: { settings.newExcluded != nil }, set: { _ in })
  }

  private var about: some View {
    VStack(alignment: .leading, spacing: 12) {
      Text("about").foregroundStyle(.textSecondary).accessibilityAddTraits(.isHeader)
      LabeledContent("version", value: build.version ?? "")
      LabeledContent("commit", value: build.commit ?? "")
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard()
  }
}

/// A line for each stored setting that could not be used, and the way to a new excluded list while
/// the stored one is unreadable.
private struct FaultsCard: View {
  let settings: SettingsModel
  let startNewList: () -> Void

  @Environment(\.horizontalSizeClass) private var sizeClass
  /// How wide the button is where the width is regular. It grows with the text in it.
  @ScaledMetric(relativeTo: .headline) private var actionWidth = Layout.actionWidth

  var body: some View {
    VStack(alignment: .leading, spacing: 16) {
      VStack(alignment: .leading, spacing: 12) {
        ForEach(Array(settings.faults.enumerated()), id: \.offset) { _, line in TonedText(line) }
      }
      if settings.excludedLock != nil {
        Button("START NEW LIST", action: startNewList)
          .buttonStyle(.action(.stop))
          .frame(maxWidth: sizeClass == .regular ? actionWidth : .infinity)
          .frame(maxWidth: .infinity, alignment: .trailing)
      }
    }
    .padding(Layout.cardPadding)
    .frame(maxWidth: .infinity, alignment: .leading)
    .glassCard()
  }
}

/// The line an empty state shows, in the theme's type rather than the system's.
private struct EmptyTitle: View {
  let title: LocalizedStringKey

  init(_ title: LocalizedStringKey) {
    self.title = title
  }

  var body: some View {
    Text(title).themeFont(.title).foregroundStyle(.textSecondary)
  }
}
