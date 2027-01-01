import SwiftUI
import WartuiCore

/// A tab that scrolls and ends in buttons: the core's line as the prompt, with something small at
/// the end of its row, or under it at the accessibility text sizes, then the core's notice while
/// there is one, and the content. A page whose navigation bar heads it has no line. The ground is the
/// caller's (`screenGround`), since two of these can stand side by side on one.
///
/// The buttons stand in a bar over the tab bar where the width is compact, and under the content at
/// the trailing edge where it is regular. At the accessibility text sizes a bar of them could cover
/// most of a small phone, so they go under the content at a compact width too, and scroll with it.
struct ActionScreen<Accessory: View, Content: View, Actions: View>: View {
  let line: TextLine?
  let notice: Notice?
  let accessory: Accessory
  let content: Content
  let actions: Actions

  @Environment(\.horizontalSizeClass) private var sizeClass
  @Environment(\.dynamicTypeSize) private var typeSize
  /// How far an iPad window's controls reach in from the scroll view's edge, where they stand in the
  /// prompt's row: a narrow window has no row above it for them. `containerCornerOffset` moves
  /// nothing inside a scroll view, so the prompt takes this as padding.
  @State private var controlsWidth: CGFloat = 0

  init(
    _ line: TextLine?,
    notice: Notice?,
    @ViewBuilder accessory: () -> Accessory = { EmptyView() },
    @ViewBuilder content: () -> Content,
    @ViewBuilder actions: () -> Actions
  ) {
    self.line = line
    self.notice = notice
    self.accessory = accessory()
    self.content = content()
    self.actions = actions()
  }

  var body: some View {
    let gap = Layout.cardGap(for: sizeClass)
    let margin = Layout.screenMargin(for: sizeClass)
    ScrollView {
      GlassEffectContainer {
        VStack(alignment: .leading, spacing: gap) {
          if let line {
            promptLayout {
              PromptLine(Text(verbatim: line.text), color: line.tone.color)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.leading, max(0, controlsWidth - margin))
              accessory
            }
          }
          if let notice { NoticeCard(notice: notice) }
          content
          if sizeClass == .regular {
            trailingActions
          } else if !hasActionBar {
            stackedActions
          }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
      }
    }
    .onGeometryChange(for: CGFloat.self) {
      let controls = $0.containerCornerInsets.topLeading
      return controls.height > $0.safeAreaInsets.top ? controls.width : 0
    } action: {
      controlsWidth = $0
    }
    // Margins and not padding, which would cut a card's glow off at the scroll view's edge.
    .contentMargins(.horizontal, margin, for: .scrollContent)
    .scrollBounceBehavior(.basedOnSize)
    .safeAreaBar(edge: .bottom) {
      if hasActionBar {
        stackedActions.padding(.horizontal, margin)
      }
    }
    .themeFont(.body)
    .foregroundStyle(.text)
  }

  private var promptLayout: AnyLayout {
    typeSize.isAccessibilitySize
      ? AnyLayout(VStackLayout(alignment: .leading, spacing: 12))
      : AnyLayout(HStackLayout(spacing: 12))
  }

  private var hasActionBar: Bool { sizeClass != .regular && !typeSize.isAccessibilitySize }

  /// The buttons under each other, clear of the tab bar.
  private var stackedActions: some View {
    let gap = Layout.cardGap(for: sizeClass)
    return VStack(spacing: gap) { actions }.padding(.bottom, gap)
  }

  private var trailingActions: some View {
    ViewThatFits(in: .horizontal) {
      HStack(alignment: .top, spacing: 12) { sizedActions }
      VStack(alignment: .trailing, spacing: 12) { sizedActions }
    }
    .frame(maxWidth: .infinity, alignment: .trailing)
  }

  private var sizedActions: some View {
    ForEach(subviews: actions) { $0.actionWidth() }
  }
}
