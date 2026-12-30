import SwiftUI
import WartuiCore

/// Where rows are placed, and that only the phone's radios scan when no device is connected.
struct ScanTab: View {
  let scan: ScanModel

  var body: some View {
    ScrollView {
      VStack(alignment: .leading, spacing: 4) {
        TonedText(scan.position)
        if let noDevice = scan.noDevice { TonedText(noDevice) }
      }
      .frame(maxWidth: .infinity, alignment: .leading)
    }
  }
}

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

struct SettingsTab: View {
  let build: BuildInfo

  var body: some View {
    ScrollView {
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
