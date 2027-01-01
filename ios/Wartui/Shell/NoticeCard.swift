import SwiftUI
import WartuiCore

/// What the core tells the operator once, such as whether a capture was saved. The core takes it
/// away by itself, so the card has nothing to dismiss it with.
struct NoticeCard: View {
  let notice: Notice

  var body: some View {
    TonedText(notice.line)
      .padding(Layout.cardPadding)
      .frame(maxWidth: .infinity, alignment: .leading)
      .glassCard(.lineCard)
  }
}

#if DEBUG
  #Preview {
    if let notice = SampleModel.disconnected.notice {
      NoticeCard(notice: notice).padding().screenGround()
    }
  }
#endif
