import ArgumentParser
import Foundation

/// The command-line mode of the app, through the same backend.
struct SideroadCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "sideroad",
        abstract: "Sign iOS apps with an Apple Account and install them.",
        subcommands: [
            DevicesCommand.self,
            AccountsCommand.self,
            TeamsCommand.self,
            ProfilesCommand.self,
            InstallCommand.self,
            ExportCommand.self,
            TrustCommand.self,
            PairingCommand.self,
        ]
    )

    /// Whether the app was launched as a command: through the `sideroad`
    /// link, or with a first argument such as `devices`, even unknown, to
    /// report it. The system passes its own arguments starting with a dash,
    /// such as `-NSDocumentRevisionsDebugMode YES`: they open the app.
    static func isRequested(by arguments: [String]) -> Bool {
        if arguments.first.map({ URL(filePath: $0).lastPathComponent })
            == configuration.commandName
        {
            return true
        }
        guard arguments.count > 1 else { return false }
        return !arguments[1].hasPrefix("-")
            || ["--help", "-h"].contains(arguments[1])
    }

    /// Runs the command in English, the language of the help, then quits.
    static func runAndExit() -> Never {
        startAgainInsideTheApp()
        UserDefaults.standard.setVolatileDomain(
            ["AppleLanguages": ["en"], "AppleLocale": "en_US"],
            forName: UserDefaults.argumentDomain
        )
        Task {
            await main()
            Foundation.exit(EXIT_SUCCESS)
        }
        dispatchMain()
    }
}

extension SideroadCommand {
    /// Launched through the `sideroad` link, the system doesn't find the app
    /// around the executable, nor its settings: start again from the
    /// executable inside the app, with the same arguments.
    private static func startAgainInsideTheApp() {
        guard Bundle.main.bundleIdentifier == nil,
              let path = Bundle.main.executablePath
        else { return }
        let resolved = URL(filePath: path).resolvingSymlinksInPath()
            .path(percentEncoded: false)
        guard resolved != path else { return }
        let arguments = CommandLine.arguments.map { strdup($0) } + [nil]
        execv(resolved, arguments)
        // Only returns when it fails: go on without the settings.
    }
}

/// An error shown as Sideroad shows it in its windows.
struct CommandFailure: Error, CustomStringConvertible {
    let description: String

    init(_ description: String) {
        self.description = description
    }

    init(title: String, error: any Error) {
        let presented = PresentedError(title: title, error: error)
        description = "\(presented.title) \(presented.message)"
    }
}

/// A table with a header underlined with dashes, its columns aligned with
/// spaces.
func printTable(_ header: [String], _ rows: [[String]]) {
    let widths = header.indices.map { column in
        ([header] + rows).map { $0[column].count }.max() ?? 0
    }
    let rule = widths.map { String(repeating: "-", count: $0) }
    let lines = [header, rule] + rows
    for line in lines {
        let cells = line.enumerated().map { column, value in
            column == line.count - 1
                ? value
                : value.padding(toLength: widths[column], withPad: " ", startingAt: 0)
        }
        var text = cells.joined(separator: "   ")
        while text.last == " " { text.removeLast() }
        print(text)
    }
}
