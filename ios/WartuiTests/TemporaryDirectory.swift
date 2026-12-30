import Foundation

/// Runs `work` with a new directory of its own, and removes it after.
nonisolated func withTemporaryDirectory(_ work: (URL) throws -> Void) throws {
  let directory = URL.temporaryDirectory.appending(path: UUID().uuidString)
  try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
  defer { try? FileManager.default.removeItem(at: directory) }
  try work(directory)
}
