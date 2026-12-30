#if DEBUG
  import SwiftUI

  /// A gallery's frame: the ground, a prompt line and the screen's margins.
  struct GalleryScreen<Content: View>: View {
    let title: String
    @ViewBuilder let content: Content

    @Environment(\.horizontalSizeClass) private var sizeClass

    var body: some View {
      GlassEffectContainer {
        VStack(alignment: .leading, spacing: Layout.cardGap(for: sizeClass)) {
          PromptLine(Text(verbatim: title))
          content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
      }
      .padding(.horizontal, Layout.screenMargin(for: sizeClass))
      .themeFont(.body)
      .foregroundStyle(.text)
      .screenGround()
    }
  }

  struct ColorsGallery: View {
    private let tokens: [(name: String, color: Color)] = [
      ("ground", .ground), ("auraInner", .auraInner), ("auraOuter", .auraOuter),
      ("text", .text), ("textSecondary", .textSecondary), ("textTertiary", .textTertiary),
      ("wifi", .wifi), ("bluetooth", .bluetooth),
      ("ok", .ok), ("warning", .warning), ("fault", .fault), ("stop", .stop),
      ("hairline", .hairline), ("scanline", .scanline),
    ]

    var body: some View {
      GalleryScreen(title: "colors") {
        ForEach(tokens, id: \.name) { token in
          HStack(spacing: 12) {
            RoundedRectangle(cornerRadius: 8)
              .fill(token.color)
              .stroke(.hairline)
              .frame(width: 72, height: 32)
            Text(verbatim: token.name)
          }
        }
      }
    }
  }

  struct TypeGallery: View {
    @Environment(\.horizontalSizeClass) private var sizeClass

    var body: some View {
      GalleryScreen(title: "type") {
        ForEach(TypeToken.allCases, id: \.self) { token in
          VStack(alignment: .leading, spacing: 0) {
            Text(verbatim: sample(of: token))
              .lineLimit(1)
              .themeFont(token, minimumScale: 0.9)
            Text(verbatim: "\(token.rawValue) \(Int(token.size(for: sizeClass)))")
              .themeFont(.label)
              .foregroundStyle(.textSecondary)
          }
        }
      }
    }

    private func sample(of token: TypeToken) -> String {
      switch token {
      case .glance, .glanceSecond: "1,204"
      case .title, .button, .body, .label: "N7 on channel 149"
      }
    }
  }

  struct StylesGallery: View {
    var body: some View {
      GalleryScreen(title: "styles") {
        VStack(alignment: .leading, spacing: 8) {
          BigCount(value: 128_204, caption: Text("unique APs"), radio: .wifi)
          BigCount(
            value: 6_318, caption: Text("unique BLE"), radio: .bluetooth, token: .glanceSecond)
        }
        .padding(Layout.cardPadding)
        .frame(maxWidth: .infinity, alignment: .leading)
        .glassCard(.countsCard)
        Text(verbatim: "card")
          .padding(Layout.cardPadding)
          .frame(maxWidth: .infinity, alignment: .leading)
          .glassCard(.card)
        Text(verbatim: "lineCard")
          .padding(Layout.cardPadding)
          .frame(maxWidth: .infinity, alignment: .leading)
          .glassCard(.lineCard)
        HStack {
          Text(verbatim: "00:42:17").chip()
          Label {
            Text(verbatim: "phone")
          } icon: {
            Image(systemName: "location")
          }
          .chip()
        }
        Button("START") {}.buttonStyle(.action(.start))
        Button("STOP") {}.buttonStyle(.action(.stop))
      }
    }
  }

  struct ChartGallery: View {
    @State var style: ChannelsStyle

    var body: some View {
      GalleryScreen(title: "channels") {
        ChannelsCard(bars: SampleBars.bars, bandNames: SampleBars.names, style: $style)
      }
    }
  }

  #Preview("colors") { ColorsGallery() }
  #Preview("type") { TypeGallery() }
  #Preview("styles") { StylesGallery() }
  #Preview("chart") { ChartGallery(style: .glow) }
#endif
