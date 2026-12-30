import Synchronization

@testable import Wartui

/// Keeps the app's log lines, for a test to read.
nonisolated final class RecordingLog: AppLog {
  private let kept = Mutex<[String]>([])

  var lines: [String] { kept.withLock { $0 } }

  func warn(_ message: String) { kept.withLock { $0.append(message) } }
}
