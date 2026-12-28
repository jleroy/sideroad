import ArgumentParser
import Foundation

struct DevicesCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "devices",
        abstract: "List this Mac and the devices connected to it."
    )

    func run() async throws {
        let devices: [DeviceInfo]
        do {
            devices = try await connectedDevices(macName: DeviceInfo.computerName ?? "")
        } catch {
            throw CommandFailure(title: "The devices could not be listed.", error: error)
        }
        printTable(
            ["UDID", "Kind", "Connection", "System", "Name"],
            devices.map { device in
                [
                    device.udid,
                    device.kind.commandName,
                    device.connection.commandName,
                    device.osVersion,
                    device.displayName,
                ]
            }
        )
    }
}

struct AccountsCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "accounts",
        abstract: "List the Apple Accounts added in Sideroad."
    )

    @MainActor
    func run() async throws {
        printTable(
            ["Account", "First Name"],
            AccountsModel().accounts.map { [$0.canonicalName, $0.firstName] }
        )
    }
}

struct TeamsCommand: AsyncParsableCommand {
    static let configuration = CommandConfiguration(
        commandName: "teams",
        abstract: "List the teams of the Apple Accounts."
    )

    @Option(help: "Only list the teams of the account with this address.")
    var account: String?

    @MainActor
    func run() async throws {
        let model = AccountsModel()
        await model.refreshExpiredTeams()
        var accounts = model.accounts
        if let account {
            accounts = accounts.filter { $0.canonicalName == account }
            guard !accounts.isEmpty else {
                throw CommandFailure("No account has the address \(account).")
            }
        }
        printTable(
            ["Account", "Team ID", "Name", "Type"],
            accounts.flatMap { account in
                account.teams.map { team in
                    [account.canonicalName, team.id, team.name, team.isFree ? "free" : "paid"]
                }
            }
        )
    }
}

private extension DeviceKind {
    var commandName: String {
        switch self {
        case .mac: "mac"
        case .iPhone: "iphone"
        case .iPad: "ipad"
        case .iPod: "ipod"
        case .appleTv: "appletv"
        case .appleWatch: "applewatch"
        case .visionPro: "visionpro"
        case .unknown: "unknown"
        }
    }
}

private extension ConnectionKind {
    var commandName: String {
        switch self {
        case .local: "local"
        case .usb: "usb"
        case .network: "wifi"
        }
    }
}
