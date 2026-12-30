import Foundation

/// What this build says it is, from the build settings `Info.plist` carries
/// (`tools/ios/build-info.sh`).
nonisolated struct BuildInfo: Equatable, Sendable {
  let version: String?
  let commit: String?
  /// The release this build was made for, or nil for a build made for none.
  let releaseTag: String?

  static let current = BuildInfo(info: Bundle.main.infoDictionary ?? [:])

  init(info: [String: Any]) {
    func text(_ key: String) -> String? {
      guard let value = info[key] as? String, !value.isEmpty else { return nil }
      return value
    }
    version = text("CFBundleShortVersionString")
    commit = text("WartuiCommit")
    releaseTag = text("WartuiReleaseTag")
  }
}
