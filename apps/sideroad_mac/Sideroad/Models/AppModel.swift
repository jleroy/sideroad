import AppKit
import Observation

/// State shared by the windows of the app: connected devices, selected
/// device, and the app being signed.
@MainActor
@Observable
final class AppModel {
    /// Connected devices by name, and this Mac.
    private(set) var devices: [DeviceInfo] = []
    var selectedDeviceID: DeviceInfo.ID?

    /// App opened for signing, shown in place of the drop zone.
    private(set) var session: SigningSession?
    private(set) var isOpeningPackage = false
    /// Whether the open panel is shown.
    var isImporterPresented = false

    var presentedError: PresentedError?

    private var isMonitoringDevices = false

    var selectedDevice: DeviceInfo? {
        devices.first { $0.id == selectedDeviceID }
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
        startDeviceMonitor(observer: DeviceEventForwarder(continuation: continuation))

        Task {
            for await event in events {
                handle(event)
            }
        }
    }

    private func handle(_ event: DeviceEvent) {
        switch event {
        case .connected(let device):
            devices.removeAll { $0.id == device.id }
            devices.append(device)
            devices.sort { $0.displayName.localizedStandardCompare($1.displayName) == .orderedAscending }
            if selectedDevice == nil {
                selectedDeviceID = (thisMac ?? connectedDevices.first)?.id
            }
        case .disconnected(let id):
            devices.removeAll { $0.id == id }
            if selectedDeviceID == id {
                selectedDeviceID = (thisMac ?? connectedDevices.first)?.id
            }
        }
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
        model.selectedDeviceID = 1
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
