import SwiftUI
import UniformTypeIdentifiers

/// Provisioning profiles imported with the private key of their
/// certificate, to sign apps without an Apple Account.
struct ProfilesSettings: View {
    @Bindable var model: ProfilesModel
    @State private var profileToRemove: ProfilesModel.SavedProfile?
    @State private var profileToRename: ProfilesModel.SavedProfile?
    @State private var profileToRestore: ProfilesModel.SavedProfile?
    @State private var newName = ""
    /// Height of the details of the selected profile with at most
    /// `visibleDevices` devices, which the tab grows to.
    @State private var detailHeight: CGFloat = 0

    private static let minimumHeight: CGFloat = 340
    private static let visibleDevices = 3

    var body: some View {
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                List(selection: $model.selectedID) {
                    ForEach(model.profiles) { profile in
                        ProfileRow(profile: profile)
                            .tag(profile.id)
                    }
                }
                .listStyle(.bordered)
                .alternatingRowBackgrounds(.disabled)
                .overlay {
                    if model.profiles.isEmpty {
                        Text("No Profiles")
                            .foregroundStyle(.secondary)
                    }
                }

                HStack(spacing: 0) {
                    Button {
                        model.isImporting = true
                    } label: {
                        Label("Import Profile", systemImage: "plus")
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    Divider()
                    Button {
                        profileToRemove = model.selectedProfile
                    } label: {
                        Label("Remove Profile", systemImage: "minus")
                            .frame(width: 22, height: 22)
                            .contentShape(.rect)
                    }
                    .disabled(model.selectedProfile == nil)
                    Divider()
                    Spacer()
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .frame(height: 22)
                .background(.background)
                .overlay(alignment: .top) { Divider() }
            }
            .frame(width: 220)
            .clipShape(.rect(cornerRadius: 6))
            .overlay {
                RoundedRectangle(cornerRadius: 6)
                    .strokeBorder(.separator)
            }
            .padding([.leading, .vertical], 20)

            Group {
                if let profile = model.selectedProfile {
                    ProfileDetail(
                        profile: profile,
                        rename: {
                            newName = profile.name
                            profileToRename = profile
                        },
                        restoreName: { profileToRestore = profile }
                    )
                        .scrollDisabled(
                            profile.info.devices.count <= Self.visibleDevices
                        )
                        .background {
                            ProfileDetail(
                                profile: profile,
                                deviceLimit: Self.visibleDevices
                            )
                            .scrollDisabled(true)
                            .fixedSize(horizontal: false, vertical: true)
                            .hidden()
                            .onGeometryChange(for: CGFloat.self) {
                                $0.size.height
                            } action: {
                                detailHeight = $0.rounded(.up)
                            }
                        }
                } else {
                    ContentUnavailableView {
                        Label("No Profile", systemImage: "checkmark.seal")
                    } description: {
                        Text("Import provisioning profiles and their certificates from a third-party developer account to sign your apps.")
                    } actions: {
                        Button("Import Profile…") {
                            model.isImporting = true
                        }
                    }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        }
        .frame(height: max(
            Self.minimumHeight,
            model.selectedProfile == nil ? 0 : detailHeight
        ))
        .onAppear {
            if model.selectedProfile == nil {
                model.selectedID = model.profiles.first?.id
            }
        }
        .sheet(isPresented: $model.isImporting) {
            ImportProfileSheet(model: model)
        }
        .confirmationDialog(
            "Remove “\(profileToRemove?.name ?? "")” from This Mac?",
            isPresented: Binding(
                get: { profileToRemove != nil },
                set: { if !$0 { profileToRemove = nil } }
            ),
            presenting: profileToRemove
        ) { profile in
            Button("Remove", role: .destructive) {
                do {
                    try model.remove(profile)
                } catch {
                    model.presentedError = PresentedError(
                        title: String(localized: "The provisioning profile could not be removed."),
                        error: error
                    )
                }
            }
            Button("Cancel", role: .cancel) {}
        } message: { _ in
            Text("Apps already installed with this profile keep working until it expires.")
        }
        .confirmationDialog(
            "Restore the original name of the profile?",
            isPresented: Binding(
                get: { profileToRestore != nil },
                set: { if !$0 { profileToRestore = nil } }
            ),
            presenting: profileToRestore
        ) { profile in
            Button("Restore") {
                model.rename(profile.id, to: nil)
            }
            Button("Cancel", role: .cancel) {}
        } message: { profile in
            Text("The profile will be named “\(profile.info.name)” again.")
        }
        .alert(
            "Rename Profile",
            isPresented: Binding(
                get: { profileToRename != nil },
                set: { if !$0 { profileToRename = nil } }
            ),
            presenting: profileToRename
        ) { profile in
            TextField("Name", text: $newName, prompt: Text(profile.info.name))
            Button("Rename") {
                model.rename(profile.id, to: newName)
            }
            .keyboardShortcut(.defaultAction)
            Button("Cancel", role: .cancel) {}
        }
        .alert(
            model.presentedError?.title ?? "",
            isPresented: Binding(
                get: { model.presentedError != nil && !model.isImporting },
                set: { if !$0 { model.presentedError = nil } }
            ),
            presenting: model.presentedError
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
    }
}

private struct ProfileRow: View {
    let profile: ProfilesModel.SavedProfile

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(profile.name)
                .lineLimit(1)
            Text("\(profile.info.teamName) (\(profile.info.teamId))")
                .font(.caption)
                .foregroundStyle(.secondary)
                .lineLimit(1)
        }
        .padding(.vertical, 2)
    }
}

private struct ProfileDetail: View {
    private let saved: ProfilesModel.SavedProfile
    /// Number of devices listed, all if nil.
    private let deviceLimit: Int?
    private let rename: () -> Void
    private let restoreName: () -> Void

    init(
        profile: ProfilesModel.SavedProfile,
        deviceLimit: Int? = nil,
        rename: @escaping () -> Void = {},
        restoreName: @escaping () -> Void = {}
    ) {
        saved = profile
        self.deviceLimit = deviceLimit
        self.rename = rename
        self.restoreName = restoreName
    }

    private var profile: ProfileInfo { saved.info }

    var body: some View {
        Form {
            Section {
                if saved.customName != nil {
                    LabeledContent("Name", value: profile.name)
                }
                LabeledContent("Team", value: "\(profile.teamName) (\(profile.teamId))")
                LabeledContent("App ID") {
                    Text(profile.appIdentifier == "*"
                        ? String(localized: "All apps")
                        : profile.appIdentifier)
                }
                LabeledContent("Expires") {
                    Text(profile.expiration?.formatted(date: .abbreviated, time: .shortened) ?? "—")
                }
                LabeledContent("Devices") {
                    if profile.allDevices {
                        Text("All devices")
                    } else if profile.devices.count == 1 {
                        Text("1 device")
                    } else {
                        Text("\(profile.devices.count) devices")
                    }
                }
                LabeledContent("UUID") {
                    Text(profile.uuid)
                        .textSelection(.enabled)
                }
            } header: {
                HStack(spacing: 4) {
                    Text(saved.name)
                    Button("Rename Profile", systemImage: "pencil", action: rename)
                        .help("Rename Profile")
                    if saved.customName != nil {
                        Button("Restore Original Name", systemImage: "arrow.uturn.backward", action: restoreName)
                            .help("Restore Original Name")
                    }
                }
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
            }
            if !profile.allDevices, !profile.devices.isEmpty {
                Section("Allowed Devices") {
                    ForEach(
                        profile.devices.prefix(deviceLimit ?? .max),
                        id: \.self
                    ) { udid in
                        LabeledContent {
                            CopyButton("Copy UDID", value: udid)
                        } label: {
                            Text(udid)
                                .font(.callout.monospaced())
                                .textSelection(.enabled)
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .scrollContentBackground(.hidden)
    }
}

/// Chooses the provisioning profile and the certificate file to import,
/// asking for the password of the certificate only if it has one.
private struct ImportProfileSheet: View {
    let model: ProfilesModel
    @Environment(\.dismiss) private var dismiss
    @State private var profileURL: URL?
    @State private var pkcs12URL: URL?
    @State private var password = ""
    @State private var needsPassword = false
    @State private var isImporting = false
    @State private var error: PresentedError?
    /// What the open panel chooses; kept after it closes, for its result.
    @State private var chooser = Chooser.profile
    @State private var isChoosing = false

    private enum Chooser {
        case profile, pkcs12

        var contentTypes: [UTType] {
            switch self {
            case .profile:
                [UTType(filenameExtension: "mobileprovision")].compactMap(\.self)
            case .pkcs12:
                [.pkcs12]
            }
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Form {
                Section {
                    fileRow("Provisioning Profile", url: profileURL, chooser: .profile)
                    fileRow("Certificate", url: pkcs12URL, chooser: .pkcs12)
                    if needsPassword {
                        SecureField("Password", text: $password)
                    }
                } header: {
                    Text("Import a Provisioning Profile")
                } footer: {
                    Text("Choose a provisioning profile (.mobileprovision) and the certificate file (.p12) of its private key.")
                        .foregroundStyle(.secondary)
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .scrollDisabled(true)
            .fixedSize(horizontal: false, vertical: true)

            HStack {
                if isImporting {
                    ProgressView()
                        .controlSize(.small)
                }
                Spacer()
                Button("Cancel", role: .cancel) {
                    dismiss()
                }
                .keyboardShortcut(.cancelAction)
                Button("Import") {
                    importProfile()
                }
                .keyboardShortcut(.defaultAction)
                .disabled(profileURL == nil || pkcs12URL == nil || (needsPassword && password.isEmpty) || isImporting)
            }
            .padding([.horizontal, .bottom], 20)
        }
        .frame(width: 460)
        .fileImporter(
            isPresented: $isChoosing,
            allowedContentTypes: chooser.contentTypes
        ) { result in
            guard case .success(let url) = result else { return }
            switch chooser {
            case .profile:
                profileURL = url
            case .pkcs12:
                pkcs12URL = url
                // Another file may have no password.
                needsPassword = false
                password = ""
            }
        }
        .alert(
            error?.title ?? "",
            isPresented: Binding(
                get: { error != nil },
                set: { if !$0 { error = nil } }
            ),
            presenting: error
        ) { _ in
            Button("OK") {}
        } message: { error in
            Text(error.message)
        }
    }

    private func fileRow(_ title: LocalizedStringKey, url: URL?, chooser: Chooser) -> some View {
        LabeledContent(title) {
            HStack {
                if let url {
                    Text(url.lastPathComponent)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(url.path(percentEncoded: false))
                } else {
                    Text("None")
                        .foregroundStyle(.secondary)
                }
                Button("Choose…") {
                    self.chooser = chooser
                    isChoosing = true
                }
            }
        }
    }

    private func importProfile() {
        guard let profileURL, let pkcs12URL else { return }
        isImporting = true
        Task {
            defer { isImporting = false }
            do {
                try await model.add(profile: profileURL, pkcs12: pkcs12URL, password: password)
                dismiss()
            } catch SideroadError.CertificatePasswordRequired where !needsPassword {
                // The field only appears for certificates that need it.
                needsPassword = true
            } catch {
                self.error = PresentedError(
                    title: String(localized: "The provisioning profile could not be imported."),
                    error: error
                )
            }
        }
    }
}
