import Foundation
import OSLog
import WartuiCore

/// The app's own log lines, behind a protocol so a test reads what they say.
///
/// A line names a step and an error's kind. It never holds an error's text, an API key or an SSID
/// (`.claude/rules/operator-text.md`).
nonisolated protocol AppLog: Sendable {
  func warn(_ message: String)
}

nonisolated extension AppLog {
  /// Logs a failure of `step`.
  func warn(step: String, error: (any Error)?) {
    warn(.failure(step: step, error))
  }
}

nonisolated extension String {
  /// What a log calls a failure of `step`. It names the error by its kind, and never its text.
  static func failure(step: String, _ error: (any Error)?) -> String {
    "\(step) failed" + (error.map { ": \($0.logKind)" } ?? "")
  }
}

nonisolated extension Error {
  /// What a log line calls this error: its domain and code, never its text.
  var logKind: String {
    let error = self as NSError
    return "\(error.domain) \(error.code)"
  }
}

nonisolated extension Logger {
  fileprivate static let app = "racing.deadbear.wartui"
}

/// The app's lines, in the system log.
nonisolated struct SystemLog: AppLog {
  private let logger = Logger(subsystem: Logger.app, category: "app")

  func warn(_ message: String) {
    logger.warning("\(message, privacy: .public)")
  }
}

/// The Rust library's lines, in the system log, each under the module it came from.
///
/// They are public there, since a redacted line helps no bug report. The library logs no API key
/// and no excluded SSID at any level (AGENTS.md § "Invariants that are easy to break").
nonisolated final class SystemLogSink: LogSink {
  func log(level: LogLevel, target: String, message: String) {
    let logger = Logger(subsystem: Logger.app, category: target)
    switch level {
    case .error: logger.error("\(message, privacy: .public)")
    case .warn: logger.warning("\(message, privacy: .public)")
    case .info: logger.info("\(message, privacy: .public)")
    case .debug: logger.debug("\(message, privacy: .public)")
    case .trace: logger.trace("\(message, privacy: .public)")
    }
  }
}
