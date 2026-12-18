import AppKit
import Observation

/// State shared by the windows of the app: connected devices, selected
/// device, and the app being signed.
@MainActor
@Observable
final class AppModel {
    /// Connected devices by name, and this Mac: one per UDID, through its
    /// preferred connection.
    private(set) var devices: [DeviceInfo] = []
    /// UDID of the selected device, kept when its connection changes.
    var selectedDeviceID: String?
    /// Connections of each device by UDID: a device can be connected over
    /// USB and over Wi‑Fi at the same time.
    private var connections: [String: [DeviceInfo]] = [:]

    /// App opened for signing, shown in place of the drop zone.
    private(set) var session: SigningSession?
    private(set) var isOpeningPackage = false
    /// Whether the open panel is shown.
    var isImporterPresented = false

    var presentedError: PresentedError?

    /// Whether the pairing file sheet of the selected device is shown.
    var isPairingPresented = false
    /// Device being paired with this Mac again.
    var deviceToTrust: DeviceInfo?

    private var isMonitoringDevices = false

    var selectedDevice: DeviceInfo? {
        devices.first { $0.udid == selectedDeviceID }
    }

    var thisMac: DeviceInfo? {
        devices.first { $0.kind == .mac }
    }

    /// iPhones, iPads and other devices connected to this Mac.
    var connectedDevices: [DeviceInfo] {
        devices.filter { $0.kind != .mac }
    }

    // MARK: Devices

    func startMonitoringDevices() {
        guard !isMonitoringDevices else { return }
        isMonitoringDevices = true

        let (events, continuation) = AsyncStream<DeviceEvent>.makeStream()
        startDeviceMonitor(
            observer: DeviceEventForwarder(continuation: continuation),
            macName: DeviceInfo.computerName ?? ""
        )

        Task {
            for await event in events {
                handle(event)
            }
        }
    }

    private func handle(_ event: DeviceEvent) {
        switch event {
        case .connected(let device):
            removeConnection(device.id)
            connections[device.udid, default: []].append(device)
        case .disconnected(let id):
            removeConnection(id)
        }

        devices = connections.values
            .compactMap { $0.min { $0.connectionPriority < $1.connectionPriority } }
            .sorted { $0.displayName.localizedStandardCompare($1.displayName) == .orderedAscending }
        if selectedDevice == nil {
            selectedDeviceID = (thisMac ?? connectedDevices.first)?.udid
        }
    }

    private func removeConnection(_ id: UInt32) {
        for (udid, devices) in connections {
            let remaining = devices.filter { $0.id != id }
            connections[udid] = remaining.isEmpty ? nil : remaining
        }
    }

    // MARK: Pairing

    var canShowPairing: Bool {
        !isWorking && selectedDevice?.supportsPairingFiles == true
    }

    var canTrustSelectedDevice: Bool {
        !isWorking && selectedDevice?.canTrustThisMac == true
    }

    func showPairing() {
        guard canShowPairing else { return }
        isPairingPresented = true
    }

    func trustSelectedDevice() {
        guard canTrustSelectedDevice else { return }
        deviceToTrust = selectedDevice
    }

    // MARK: Packages

    /// Whether an app is being installed or exported.
    var isWorking: Bool {
        session?.isWorking ?? false
    }

    /// Closes the opened app, to go back to the drop zone.
    func closePackage() {
        guard !isWorking else { return }
        session = nil
    }

    /// Opens an `.ipa` or `.tipa` file, in place of the opened app.
    func open(_ url: URL) {
        guard !isOpeningPackage, !isWorking else { return }
        isOpeningPackage = true

        Task {
            defer { isOpeningPackage = false }
            do {
                let package = try await openPackage(path: url.path(percentEncoded: false))
                session = SigningSession(opened: try OpenedPackage(url: url, package: package))
            } catch {
                presentedError = PresentedError(
                    title: String(localized: "The app could not be opened."),
                    error: error
                )
            }
        }
    }
}

#if DEBUG
extension AppModel {
    /// A model with sample devices, for previews.
    static func preview() -> AppModel {
        let model = AppModel()
        model.devices = [
            DeviceInfo(id: 1, udid: "1", name: "iPhone de Jonathan", kind: .iPhone, connection: .usb, modelIdentifier: "iPhone13,1", osVersion: "26.1"),
            DeviceInfo(id: 2, udid: "2", name: "iPad", kind: .iPad, connection: .network, modelIdentifier: "iPad13,4", osVersion: "26.0"),
            DeviceInfo(id: UInt32.max, udid: "3", name: "This Mac", kind: .mac, connection: .local, modelIdentifier: "", osVersion: ""),
        ]
        model.selectedDeviceID = "1"
        return model
    }
}
#endif

/// An app opened for signing.
struct OpenedPackage: Identifiable {
    let id = UUID()
    let url: URL
    let package: AppPackage
    let info: PackageInfo
    let icon: NSImage?

    init(url: URL, package: AppPackage) throws {
        self.url = url
        self.package = package
        self.info = try package.info()
        self.icon = info.iconPng.flatMap { NSImage(data: $0) }
    }
}

/// Device changes, reported by Rust from a background thread.
private enum DeviceEvent: Sendable {
    case connected(DeviceInfo)
    case disconnected(UInt32)
}

private final class DeviceEventForwarder: DeviceObserver {
    let continuation: AsyncStream<DeviceEvent>.Continuation

    init(continuation: AsyncStream<DeviceEvent>.Continuation) {
        self.continuation = continuation
    }

    func deviceConnected(device: DeviceInfo) {
        continuation.yield(.connected(device))
    }

    func deviceDisconnected(id: UInt32) {
        continuation.yield(.disconnected(id))
    }
}
