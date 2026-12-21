import ArgumentParser
import Foundation

struct TrustCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "trust",
        abstract: "Pair a device with this Mac again: the device asks whether to trust it.",
        discussion: "The device must be connected with a cable."
    )

    @Option(help: "UDID of the device: see 'sideroad devices'.")
    var device: String

    func run() async throws {
        let target = try await connectedDevice(device)
        guard target.kind != .mac else {
            throw CommandFailure("This Mac doesn’t need to trust itself: choose a device.")
        }
        printError("Unlock the device, then tap Trust when it asks whether to trust this computer.")
        do {
            try await trustDevice(udid: target.udid)
        } catch {
            throw CommandFailure(
                title: String(localized: "“\(target.displayName)” could not be paired."),
                error: error
            )
        }
        print(String(localized: "The device trusts this Mac."))
    }
}

struct PairingCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "pairing",
        abstract: "Send the pairing file of a device to an app, such as SideStore.",
        discussion: """
            Without --app, lists the apps that take a pairing file. Apps use \
            it to reach the device on their own. It needs iOS 17.4 or later.
            """
    )

    @Option(help: "UDID of the device: see 'sideroad devices'.")
    var device: String

    @Option(help: "Bundle identifier of the installed app that receives the pairing file.")
    var app: String?

    @MainActor
    func run() async throws {
        let target = try await connectedDevice(device)
        guard target.kind != .mac else {
            throw CommandFailure("This Mac doesn’t take a pairing file: choose a device.")
        }
        let apps: [PairingApp]
        do {
            apps = try await pairingApps(udid: target.udid)
        } catch {
            throw CommandFailure(
                title: String(localized: "The apps of “\(target.displayName)” could not be listed."),
                error: error
            )
        }
        guard let app else {
            printTable(
                ["Name", "Bundle ID", "Status"],
                apps.map { app in
                    [app.name, app.bundleIdentifier ?? "", status(of: app)]
                }
            )
            return
        }

        guard let chosen = apps.first(where: { $0.bundleIdentifier == app }) else {
            throw CommandFailure("No app that takes a pairing file has the bundle identifier \(app): see 'sideroad pairing --device \(target.udid)'.")
        }
        if let version = chosen.requiredOsVersion {
            throw CommandFailure("\(chosen.name) needs iOS \(version) or later to take a pairing file.")
        }
        do {
            try await installPairingFile(
                udid: target.udid,
                bundleIdentifier: app,
                hostName: DeviceInfo.computerName ?? "Mac",
                store: AccountsModel().secrets
            )
        } catch {
            throw CommandFailure(
                title: String(localized: "The pairing file could not be installed in “\(chosen.name)”."),
                error: error
            )
        }
        print("Sent the pairing file to “\(chosen.name)”.")
    }

    private func status(of app: PairingApp) -> String {
        if let version = app.requiredOsVersion {
            return "needs iOS \(version) or later"
        }
        return app.bundleIdentifier == nil ? "not installed" : "installed"
    }
}
