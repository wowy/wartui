// The license notices of the Rust crates the binding links, which an app shows with its own.
// `../../../package/build.sh ios` writes them into `Resources/` from `licenses.sh`, and the
// package carries them as a resource. Written by hand, unlike `WartuiCore.swift` beside it.

import Foundation

/// The license notices of the Rust crates `wartui-ffi` links into the app.
public enum RustLicenses {
    /// The notices as plain text: a short header, then an entry per license text naming the
    /// crates it covers. A blank line separates the entries.
    public static func text() throws -> String {
        guard let url = Bundle.module.url(forResource: "rust-crates", withExtension: "txt") else {
            throw CocoaError(.fileNoSuchFile)
        }
        return try String(contentsOf: url, encoding: .utf8)
    }
}
