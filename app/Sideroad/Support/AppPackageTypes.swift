import Foundation
import UniformTypeIdentifiers

extension UTType {
    /// iOS app archive (`.ipa`).
    static let ipa = UTType(importedAs: "com.apple.itunes.ipa", conformingTo: .zip)
    /// TrollStore app archive (`.tipa`).
    static let tipa = UTType(importedAs: "fr.harrycow.sideroad.tipa", conformingTo: .zip)

    /// The files Sideroad can sign.
    static let appPackages: [UTType] = [.ipa, .tipa]
}

extension URL {
    /// Whether this is an `.ipa` or `.tipa` file.
    var isAppPackage: Bool {
        ["ipa", "tipa"].contains(pathExtension.lowercased())
    }
}
