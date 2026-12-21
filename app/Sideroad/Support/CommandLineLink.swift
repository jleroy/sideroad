import Foundation

/// The `sideroad` link in /usr/local/bin to the executable of the app, which
/// runs the commands when launched through it.
enum CommandLineLink {
    static let path = "/usr/local/bin/sideroad"

    enum State {
        case missing
        /// A link to this copy of Sideroad.
        case installed
        /// A link to another copy of Sideroad, or another file.
        case other
    }

    static var state: State {
        let manager = FileManager.default
        guard let destination = try? manager.destinationOfSymbolicLink(atPath: path) else {
            return manager.fileExists(atPath: path) ? .other : .missing
        }
        let target = URL(filePath: destination, relativeTo: URL(filePath: "/usr/local/bin/"))
            .absoluteURL.resolvingSymlinksInPath().path(percentEncoded: false)
        return target == executable ? .installed : .other
    }

    /// Creates the link, replacing the file at its place if any.
    static func install() throws {
        guard let executable else { throw CocoaError(.fileNoSuchFile) }
        try run(
            "/bin/mkdir -p /usr/local/bin && /bin/ln -sfn \(quoted(executable)) \(quoted(path))"
        )
    }

    static func remove() throws {
        try run("/bin/rm -f \(quoted(path))")
    }

    private static var executable: String? {
        Bundle.main.executableURL?.resolvingSymlinksInPath().path(percentEncoded: false)
    }

    /// Runs the shell command, asking for an administrator password only if
    /// this account can't write in /usr/local/bin, as on most Macs.
    private static func run(_ command: String) throws {
        let process = Process()
        process.executableURL = URL(filePath: "/bin/sh")
        process.arguments = ["-c", command]
        process.standardError = FileHandle.nullDevice
        try process.run()
        process.waitUntilExit()
        guard process.terminationStatus != 0 else { return }

        let source = "do shell script \(appleScriptString(command)) with administrator privileges"
        var error: NSDictionary?
        NSAppleScript(source: source)?.executeAndReturnError(&error)
        if let error {
            // -128: the user canceled the password prompt.
            if error[NSAppleScript.errorNumber] as? Int == -128 {
                throw CocoaError(.userCancelled)
            }
            throw CocoaError(.fileWriteNoPermission, userInfo: [
                NSLocalizedDescriptionKey: error[NSAppleScript.errorMessage] as? String ?? "",
            ])
        }
    }

    private static func quoted(_ path: String) -> String {
        "'" + path.replacingOccurrences(of: "'", with: "'\\''") + "'"
    }

    private static func appleScriptString(_ text: String) -> String {
        "\"" + text.replacingOccurrences(of: "\\", with: "\\\\")
            .replacingOccurrences(of: "\"", with: "\\\"") + "\""
    }
}
