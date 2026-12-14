import AppKit
import Observation

/// Signing options of an opened app, and the signing in progress.
@MainActor
@Observable
final class SigningSession {
    enum Phase: Equatable {
        case idle
        case working(InstallStep, fraction: Double)
        /// Installed on the device with this name.
        case installed(deviceName: String)
        /// Signed and saved as an `.ipa` file.
        case exported(URL)
    }

    let opened: OpenedPackage
    var options: SigningOptions
    private(set) var phase = Phase.idle
    /// Entitlements in the chosen entitlements file.
    private(set) var entitlementKeys: [String] = []
    var presentedError: PresentedError?
    /// Whether the certificate reset alert is shown.
    var isCertificateResetPresented = false
    /// The user cancelled the installation, which stops at the next step.
    private(set) var isCancelling = false

    private var cancellation: InstallCancellation?

    private var certificateResetContinuation: CheckedContinuation<Bool, Never>?

    init(opened: OpenedPackage) {
        self.opened = opened
        self.options = opened.package.defaultOptions()
        if let path = options.entitlementsPath {
            entitlementKeys = (try? Self.entitlementKeys(at: URL(filePath: path))) ?? []
        }
    }

    // MARK: Entitlements

    /// Uses the entitlements file, if it is a valid one.
    func chooseEntitlements(at url: URL) {
        do {
            entitlementKeys = try Self.entitlementKeys(at: url)
            options.entitlementsPath = url.path(percentEncoded: false)
        } catch {
            presentedError = PresentedError(
                title: String(localized: "“\(url.lastPathComponent)” isn’t a valid entitlements file."),
                message: String(localized: "Choose a property list that contains a dictionary of entitlements.")
            )
        }
    }

    func clearEntitlements() {
        options.entitlementsPath = nil
        entitlementKeys = []
    }

    private static func entitlementKeys(at url: URL) throws -> [String] {
        let data = try Data(contentsOf: url)
        guard let entitlements = try PropertyListSerialization.propertyList(from: data, format: nil)
            as? [String: Any]
        else {
            throw CocoaError(.propertyListReadCorrupt)
        }
        return entitlements.keys.sorted()
    }

    /// Hides the result of the last installation.
    func dismissResult() {
        guard !isWorking else { return }
        phase = .idle
    }

    var isWorking: Bool {
        if case .working = phase { true } else { false }
    }

    /// Whether the installation can still be canceled: not during its last
    /// step.
    var canCancel: Bool {
        guard case .working(let step, _) = phase, !isCancelling else { return false }
        return ![.installing, .exporting, .finished].contains(step)
    }

    /// Cancels the installation, and goes back to the options.
    func cancel() {
        guard canCancel, cancellation?.cancel() == true else { return }
        isCancelling = true
    }

    /// Signs the app, then installs it on the device.
    func install(on device: DeviceInfo) {
        var options = options
        options.action = .install
        run(options, deviceID: device.id, deviceName: device.displayName, destination: nil)
    }

    /// Asks where to save the app, then signs it and saves it there.
    func export(registeringOn device: DeviceInfo?) {
        guard !isWorking else { return }

        let panel = NSSavePanel()
        panel.allowedContentTypes = [.ipa]
        panel.nameFieldStringValue = exportFileName
        panel.canCreateDirectories = true

        Task {
            let response = if let window = NSApp.keyWindow {
                await panel.beginSheetModal(for: window)
            } else {
                await panel.begin()
            }
            guard response == .OK, let destination = panel.url else { return }

            var options = options
            options.action = .export
            run(
                options,
                deviceID: device?.kind == .mac ? nil : device?.id,
                deviceName: nil,
                destination: destination
            )
        }
    }

    /// Default name of the exported file, such as
    /// "com.example.app_1.0.signed.ipa".
    private var exportFileName: String {
        let identifier = options.bundleIdentifier ?? opened.info.bundleIdentifier
        let version = options.version ?? opened.info.version
        let signature = options.mode == .unmodified ? "unsigned" : "signed"
        let base = version.isEmpty ? identifier : "\(identifier)_\(version)"
        return "\(base).\(signature).ipa"
    }

    private func run(
        _ options: SigningOptions,
        deviceID: UInt32?,
        deviceName: String?,
        destination: URL?
    ) {
        guard !isWorking else { return }
        phase = .working(.checkingAccount, fraction: 0)
        isCancelling = false
        let cancellation = InstallCancellation()
        self.cancellation = cancellation

        let (updates, continuation) = AsyncStream<(InstallStep, Double)>.makeStream()
        let progress = ProgressForwarder(continuation: continuation)
        let confirmation = CertificateResetForwarder(session: self)
        let package = opened.package

        Task {
            for await (step, fraction) in updates where isWorking {
                phase = .working(step, fraction: fraction)
            }
        }

        Task {
            defer { continuation.finish() }
            do {
                let result = try await installPackage(
                    package: package,
                    options: options,
                    deviceId: deviceID,
                    progress: progress,
                    confirmation: confirmation,
                    cancellation: cancellation
                )
                continuation.finish()
                if let path = result.exportedPath, let destination {
                    try save(URL(filePath: path), to: destination)
                    phase = .exported(destination)
                } else {
                    phase = .installed(deviceName: deviceName ?? "")
                }
            } catch SideroadError.Cancelled {
                phase = .idle
            } catch {
                phase = .idle
                presentedError = PresentedError(
                    title: deviceName.map { String(localized: "The app could not be installed on “\($0)”.") }
                        ?? String(localized: "The app could not be exported."),
                    error: error
                )
            }
        }
    }

    /// Copies the signed app to where the user chose to save it.
    private func save(_ url: URL, to destination: URL) throws {
        if FileManager.default.fileExists(atPath: destination.path(percentEncoded: false)) {
            try FileManager.default.removeItem(at: destination)
        }
        try FileManager.default.copyItem(at: url, to: destination)
    }

    // MARK: Certificate reset

    fileprivate func confirmCertificateReset() async -> Bool {
        await withCheckedContinuation { continuation in
            certificateResetContinuation = continuation
            isCertificateResetPresented = true
        }
    }

    /// Answers the certificate reset alert.
    func answerCertificateReset(_ reset: Bool) {
        isCertificateResetPresented = false
        certificateResetContinuation?.resume(returning: reset)
        certificateResetContinuation = nil
    }
}

/// Progress of the installation, reported by Rust from a background thread.
private final class ProgressForwarder: InstallProgress {
    let continuation: AsyncStream<(InstallStep, Double)>.Continuation

    init(continuation: AsyncStream<(InstallStep, Double)>.Continuation) {
        self.continuation = continuation
    }

    func update(step: InstallStep, fraction: Double) {
        continuation.yield((step, fraction))
    }
}

private final class CertificateResetForwarder: CertificateResetConfirmation {
    private let session: SigningSession

    init(session: SigningSession) {
        self.session = session
    }

    func confirmCertificateReset() async -> Bool {
        await session.confirmCertificateReset()
    }
}
