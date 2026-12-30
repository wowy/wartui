import Testing
import WartuiCore

@testable import Wartui

struct BuildInfoTests {
  @Test func `build info reads the version, commit and tag when the plist names them`() {
    let build = BuildInfo(info: [
      "CFBundleShortVersionString": "1.2.3", "WartuiCommit": "abc1234",
      "WartuiReleaseTag": "v1.2.3",
    ])

    #expect(build.version == "1.2.3")
    #expect(build.commit == "abc1234")
    #expect(build.releaseTag == "v1.2.3")
  }

  @Test func `build info has no tag when the plist's is empty`() {
    #expect(BuildInfo(info: ["WartuiReleaseTag": ""]).releaseTag == nil)
  }
}

// A Release build has no sample model.
#if DEBUG
  @MainActor
  struct AppTabTests {
    private func model(
      _ stage: Stage, over kind: LinkOver? = nil, up: Bool = false
    ) -> AppModel {
      var model = SampleModel.noDevice
      model.stage = stage
      model.link.kind = kind
      model.link.up = up
      return model
    }

    @Test(arguments: [Stage.idle, .scanning, .summary, .updating])
    func `first tab is Scan when the link is up`(stage: Stage) {
      #expect(AppTab.first(for: model(stage, over: .bluetooth, up: true)) == .scan)
    }

    @Test(arguments: [Stage.waitingForFix, .scanning, .stopping, .summary])
    func `first tab is Scan in a capture with no device`(stage: Stage) {
      #expect(AppTab.first(for: model(stage)) == .scan)
    }

    @Test(arguments: [Stage.noBridge, .connecting])
    func `first tab is Device with no device and no capture`(stage: Stage) {
      #expect(AppTab.first(for: model(stage)) == .device)
    }

    @Test(arguments: [Stage.waitingForFix, .scanning, .stopping, .summary])
    func `first tab is Device when a capture's link is down`(stage: Stage) {
      #expect(AppTab.first(for: model(stage, over: .bluetooth)) == .device)
    }
  }
#endif
