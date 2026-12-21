import AppKit
import SwiftUI

/// Installs the pairing file of a device in the apps that take one.
struct PairingSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var model: PairingModel

    init(device: DeviceInfo, records: any PairingRecordStore) {
        _model = State(
            initialValue: PairingModel(device: device, records: records)
        )
    }

    var body: some View {
        VStack(spacing: 0) {
            Form {
                Section {
                    if let apps = model.apps {
                        ForEach(apps, id: \.self) { app in
                            LabeledContent {
                                status(of: app)
                            } label: {
                                HStack(spacing: 10) {
                                    icon(of: app)
                                    VStack(alignment: .leading) {
                                        Text(app.name)
                                        Text(detail(of: app))
                                            .font(.callout)
                                            .foregroundStyle(isAvailable(app) ? .secondary : .tertiary)
                                    }
                                }
                            }
                            .foregroundStyle(isAvailable(app) ? .primary : .tertiary)
                        }
                    } else {
                        HStack {
                            Spacer()
                            ProgressView()
                                .controlSize(.small)
                            Spacer()
                        }
                    }
                } header: {
                    SheetHeader(
                        title: "Pairing File",
                        message: "Apps such as SideStore or StikDebug need a pairing file to connect to the device by themselves. It gives them full access to the device: only install it in apps you trust."
                    ) {
                        RefreshButton("Refresh Apps", isLoading: model.isLoading) {
                            await model.load()
                        }
                        .disabled(model.isInstalling)
                    }
                }
            }
            .formStyle(.grouped)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)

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
        .frame(width: 480)
        .task { await model.load() }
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

    /// Whether the pairing file can be installed in the app.
    private func isAvailable(_ app: PairingApp) -> Bool {
        app.bundleIdentifier != nil && app.requiredOsVersion == nil
    }

    /// Icon of the installed copy, or a placeholder.
    private func icon(of app: PairingApp) -> some View {
        Group {
            if let data = app.iconPng, let image = NSImage(data: data) {
                Image(nsImage: image)
                    .resizable()
                    .clipShape(.rect(cornerRadius: 7))
            } else {
                Image(systemName: "app.dashed")
                    .resizable()
                    .fontWeight(.light)
                    .foregroundStyle(.tertiary)
            }
        }
        .frame(width: 32, height: 32)
        .accessibilityHidden(true)
    }

    private func detail(of app: PairingApp) -> String {
        if let version = app.requiredOsVersion {
            String(localized: "Needs iOS \(version) or later")
        } else if let bundleIdentifier = app.bundleIdentifier {
            bundleIdentifier
        } else {
            String(localized: "Not installed")
        }
    }

    @ViewBuilder
    private func status(of app: PairingApp) -> some View {
        if let bundleIdentifier = app.bundleIdentifier, app.requiredOsVersion == nil {
            switch model.statuses[bundleIdentifier] {
            case .installing:
                ProgressView()
                    .controlSize(.small)
            case .installed:
                Label("Installed", systemImage: "checkmark.circle.fill")
                    .foregroundStyle(.secondary)
            case nil:
                Button("Install") {
                    Task { await model.install(in: app, bundleIdentifier: bundleIdentifier) }
                }
                .disabled(model.isInstalling || model.isLoading)
            }
        }
    }
}

@MainActor
@Observable
private final class PairingModel {
    enum Status {
        case installing, installed
    }

    let device: DeviceInfo
    /// The remote pairing records installed in the apps.
    let records: any PairingRecordStore
    /// Apps that take a pairing file; `nil` until loaded.
    private(set) var apps: [PairingApp]?
    private(set) var isLoading = false
    /// Installation of the pairing file, by bundle identifier.
    private(set) var statuses: [String: Status] = [:]
    var presentedError: PresentedError?

    var isInstalling: Bool {
        statuses.values.contains { $0 == .installing }
    }

    init(device: DeviceInfo, records: any PairingRecordStore) {
        self.device = device
        self.records = records
    }

    func load() async {
        isLoading = true
        defer { isLoading = false }
        do {
            apps = try await pairingApps(udid: device.udid)
            statuses = [:]
        } catch {
            apps = apps ?? []
            presentedError = PresentedError(
                title: String(localized: "The apps of “\(device.displayName)” could not be listed."),
                error: error
            )
        }
    }

    func install(in app: PairingApp, bundleIdentifier: String) async {
        statuses[bundleIdentifier] = .installing
        do {
            try await installPairingFile(
                udid: device.udid,
                bundleIdentifier: bundleIdentifier,
                hostName: DeviceInfo.computerName ?? "Mac",
                store: records
            )
            statuses[bundleIdentifier] = .installed
        } catch {
            statuses[bundleIdentifier] = nil
            presentedError = PresentedError(
                title: String(localized: "The pairing file could not be installed in “\(app.name)”."),
                error: error
            )
        }
    }
}
