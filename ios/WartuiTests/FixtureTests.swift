// A Release build has no fixtures.
#if DEBUG
  import Foundation
  import Testing

  @testable import Wartui

  struct FixtureTests {
    @Test func `request is none when no name is given`() {
      #expect(Fixture.Request(name: nil) == .none)
    }

    @Test(arguments: Fixture.allCases)
    func `request finds a fixture by its name`(fixture: Fixture) {
      #expect(Fixture.Request(name: fixture.rawValue) == .fixture(fixture))
    }

    @Test(arguments: ["gallery", "GALLERY-TYPE", ""])
    func `request keeps the name when no fixture has it`(name: String) {
      #expect(Fixture.Request(name: name) == .unknown(name))
    }

    /// The script keeps its own list, since it runs before there is an app to ask.
    @Test func `previews script draws every fixture`() throws {
      let script = try String(
        contentsOf: URL(filePath: #filePath).deletingLastPathComponent()
          .appending(path: "../../tools/ios/previews.sh").standardizedFileURL,
        encoding: .utf8)
      let list = try #require(
        script.firstMatch(of: /\nfixtures=\(\n(.*?)\n\)/.dotMatchesNewlines()))
      let names = list.1.split(separator: "\n").map { $0.trimmingPrefix(while: \.isWhitespace) }

      #expect(names.map(String.init) == Fixture.allCases.map(\.rawValue))
    }
  }
#endif
