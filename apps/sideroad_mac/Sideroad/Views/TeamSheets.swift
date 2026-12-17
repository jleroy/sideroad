import AppKit
import SwiftUI

/// App IDs registered by a team, which free accounts can only register 10
/// of every 7 days.
struct AppIDsSheet: View {
    let model: AccountsModel
    let account: AccountInfo
    let team: TeamInfo
    @State private var appIDToDelete: AppIdInfo?

    var body: some View {
        let key = model.teamKey(team, of: account)
        TeamListSheet(
            model: model,
            title: "App IDs of “\(team.name)”",
            message: team.isFree
                ? "Free Apple Accounts can register up to 10 App IDs every 7 days. Deleting an App ID doesn’t free up space: it still counts until it expires, 7 days after it was registered."
                : "Identifiers registered for the apps signed with this team.",
            summary: summary(of: model.appIDs[key]),
            rowCount: model.appIDs[key]?.count
        ) {
            RefreshButton("Refresh App IDs", isLoading: model.loadingAppIDs.contains(key)) {
                await model.loadAppIDs(of: team, account: account, reload: true)
            }
        } content: {
            if let appIDs = model.appIDs[key] {
                ForEach(appIDs, id: \.id) { appID in
                    LabeledContent {
                        CopyButton("Copy Bundle Identifier", value: appID.identifier)
                        Button("Delete…", systemImage: "trash") {
                            appIDToDelete = appID
                        }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Delete this App ID")
                        .disabled(model.loadingAppIDs.contains(key))
                    } label: {
                        Text(appID.name)
                        Text(details(of: appID))
                    }
                }
                if appIDs.isEmpty {
                    Text("No App IDs")
                        .foregroundStyle(.secondary)
                }
            }
        }
        .task(id: key) {
            await model.loadAppIDs(of: team, account: account)
        }
        .confirmationDialog(
            "Delete the App ID “\(appIDToDelete?.name ?? "")”?",
            isPresented: Binding(
                get: { appIDToDelete != nil },
                set: { if !$0 { appIDToDelete = nil } }
            ),
            presenting: appIDToDelete
        ) { appID in
            Button("Delete", role: .destructive) {
                Task { await model.deleteAppID(appID, of: team, account: account) }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("The app installed with this App ID may stop opening. Installing it again registers a new App ID.")
        }
    }

    /// Number of App IDs, and when the next one expires.
    private func summary(of appIDs: [AppIdInfo]?) -> Text? {
        guard let appIDs, !appIDs.isEmpty else { return nil }
        let count = appIDs.count
        guard let next = appIDs.compactMap(\.expirationDate).min() else {
            return count == 1
                ? Text("1 App ID registered.")
                : Text("\(count) App IDs registered.")
        }
        let date = next.formatted(date: .abbreviated, time: .shortened)
        return count == 1
            ? Text("1 App ID registered. It expires on \(date).")
            : Text("\(count) App IDs registered. The next one expires on \(date).")
    }

    private func details(of appID: AppIdInfo) -> String {
        guard let expiration = appID.expirationDate else { return appID.identifier }
        let date = expiration.formatted(date: .abbreviated, time: .shortened)
        // On its own line, so that a long identifier never splits it.
        return appID.identifier + "\n" + String(localized: "Expires \(date)")
    }
}

/// Devices registered by a team, on which its apps can be installed.
struct DevicesSheet: View {
    @Environment(AppModel.self) private var app
    let model: AccountsModel
    let account: AccountInfo
    let team: TeamInfo

    var body: some View {
        let key = model.teamKey(team, of: account)
        TeamListSheet(
            model: model,
            title: "Devices of “\(team.name)”",
            message: team.isFree
                ? "When Sideroad installs an app on a device, it registers the device with Apple. Apps signed with this team, and the .ipa files exported with it, can only be installed on these devices. Free Apple Accounts can register up to 3 devices."
                : "When Sideroad installs an app on a device, it registers the device with Apple. Apps signed with this team, and the .ipa files exported with it, can only be installed on these devices.",
            summary: summary(of: model.devices[key]),
            rowCount: model.devices[key]?.count
        ) {
            RefreshButton("Refresh Devices", isLoading: model.loadingDevices.contains(key)) {
                await model.loadDevices(of: team, account: account, reload: true)
            }
        } content: {
            if let devices = model.devices[key] {
                ForEach(devices, id: \.udid) { device in
                    LabeledContent {
                        CopyButton("Copy UDID", value: device.udid)
                    } label: {
                        Label {
                            if isThisMac(device) {
                                Text("\(device.name) \(Text("· This Mac").foregroundStyle(.secondary))")
                            } else {
                                Text(device.name)
                            }
                            Text(details(of: device))
                        } icon: {
                            Image(systemName: kind(of: device).symbolName)
                                .foregroundStyle(.secondary)
                                // Same width for all the symbols, so that the names line up.
                                .frame(width: 24)
                        }
                    }
                }
                if devices.isEmpty {
                    Text("No Devices")
                        .foregroundStyle(.secondary)
                }
            }
        }
        .task(id: key) {
            await model.loadDevices(of: team, account: account)
        }
    }

    /// Kind of the device: Apple registers Macs as iOS devices, so the kind
    /// of this Mac or of a connected device is more accurate.
    private func kind(of device: RegisteredDevice) -> DeviceKind {
        app.devices.first { $0.udid.caseInsensitiveCompare(device.udid) == .orderedSame }?.kind
            ?? device.kind
    }

    private func isThisMac(_ device: RegisteredDevice) -> Bool {
        app.devices.contains {
            $0.connection == .local && $0.udid.caseInsensitiveCompare(device.udid) == .orderedSame
        }
    }

    /// Number of devices, and when the next one expires.
    private func summary(of devices: [RegisteredDevice]?) -> Text? {
        guard let devices, !devices.isEmpty else { return nil }
        let count = devices.count
        guard let next = devices.compactMap(\.expirationDate).min() else {
            return count == 1
                ? Text("1 device registered.")
                : Text("\(count) devices registered.")
        }
        let date = next.formatted(date: .abbreviated, time: .shortened)
        return count == 1
            ? Text("1 device registered. It expires on \(date).")
            : Text("\(count) devices registered. The next one expires on \(date).")
    }

    private func details(of device: RegisteredDevice) -> String {
        guard let expiration = device.expirationDate else { return device.udid }
        let date = expiration.formatted(date: .abbreviated, time: .shortened)
        return device.udid + "\n" + String(localized: "Expires \(date)")
    }
}

/// Sheet of the settings listing the App IDs or devices of a team.
private struct TeamListSheet<Accessory: View, Content: View>: View {
    @Environment(\.dismiss) private var dismiss
    @Bindable var model: AccountsModel
    let title: LocalizedStringKey
    let message: LocalizedStringKey
    let summary: Text?
    /// Number of rows once loaded: a short list doesn't scroll.
    let rowCount: Int?
    @ViewBuilder let accessory: Accessory
    @ViewBuilder let content: Content

    var body: some View {
        VStack(spacing: 0) {
            form
            Divider()
            HStack {
                Spacer()
                Button("Done") {
                    dismiss()
                }
                .keyboardShortcut(.defaultAction)
            }
            .padding(20)
        }
        .frame(width: 520)
        .alert(
            model.presentedError?.title ?? "",
            isPresented: Binding(
                get: { model.presentedError != nil },
                set: { if !$0 { model.presentedError = nil } }
            ),
            presenting: model.presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
    }

    @ViewBuilder
    private var form: some View {
        let form = Form {
            Section {
                if rowCount == nil {
                    HStack {
                        Spacer()
                        ProgressView()
                            .controlSize(.small)
                        Spacer()
                    }
                }
                content
            } header: {
                SheetHeader(title: title, message: message) {
                    accessory
                }
            } footer: {
                if let summary {
                    summary
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
            }
        }
        .formStyle(.grouped)

        if (rowCount ?? 0) <= 5 {
            form
                .scrollDisabled(true)
                .fixedSize(horizontal: false, vertical: true)
        } else {
            form
                .frame(height: 460)
        }
    }
}

/// Icon button that copies a value to the pasteboard.
private struct CopyButton: View {
    let title: LocalizedStringKey
    let value: String

    init(_ title: LocalizedStringKey, value: String) {
        self.title = title
        self.value = value
    }

    var body: some View {
        Button(title, systemImage: "document.on.document") {
            NSPasteboard.general.clearContents()
            NSPasteboard.general.setString(value, forType: .string)
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .help(title)
    }
}
