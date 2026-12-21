import Foundation
import SystemConfiguration
import UniformTypeIdentifiers

extension DeviceInfo: Identifiable {
    /// A device can have several connections: they share its UDID.
    public var id: String { udid }
}

extension DeviceInfo {
    var displayName: String {
        if kind == .mac {
            return Self.computerName ?? String(localized: "This Mac")
        }
        return name.isEmpty ? String(localized: "Unknown Device") : name
    }

    /// SF Symbol of the device.
    var symbolName: String {
        kind.symbolName
    }

    /// Model and system, such as "iPhone 12 mini · iOS 26.1".
    var summary: String {
        [modelName, systemName].compactMap(\.self).joined(separator: " · ")
    }

    /// Marketing name of the model, such as "iPad Pro (11-inch) (3rd generation)".
    var modelName: String? {
        modelType?.localizedDescription
    }

    var isConnectedOverNetwork: Bool {
        connection == .network
    }

    /// Order in which the connections of a device are used: USB is faster
    /// and more reliable than Wi‑Fi.
    var connectionPriority: Int {
        isConnectedOverNetwork ? 1 : 0
    }

    /// Whether pairing files can be installed in its apps: remote pairing
    /// needs iOS 17.4 or later.
    var supportsPairingFiles: Bool {
        guard kind != .mac else { return false }
        let parts = osVersion.split(separator: ".").compactMap { Int($0) }
        guard let major = parts.first else { return false }
        return (major, parts.dropFirst().first ?? 0) >= (17, 4)
    }

    /// Whether it can be paired with this Mac again: iOS asks to trust the
    /// computer only over USB.
    var canTrustThisMac: Bool {
        kind != .mac && connection == .usb
    }

    private var systemName: String? {
        switch kind {
        case .mac:
            let version = ProcessInfo.processInfo.operatingSystemVersion
            return "macOS \(version.majorVersion).\(version.minorVersion).\(version.patchVersion)"
        case .iPhone, .iPod:
            return osVersion.isEmpty ? "iOS" : "iOS \(osVersion)"
        case .iPad:
            return osVersion.isEmpty ? "iPadOS" : "iPadOS \(osVersion)"
        default:
            return osVersion.isEmpty ? nil : osVersion
        }
    }

    /// Type that macOS declares for this model, if it knows it.
    private var modelType: UTType? {
        let identifier = kind == .mac ? Self.macModelIdentifier : modelIdentifier
        guard !identifier.isEmpty,
              let type = UTType(
                  tag: identifier,
                  tagClass: UTTagClass(rawValue: "com.apple.device-model-code"),
                  conformingTo: nil
              ),
              !type.isDynamic
        else { return nil }
        return type
    }

    /// Name of this Mac, as set in System Settings.
    static let computerName: String? = {
        guard let name = SCDynamicStoreCopyComputerName(nil, nil) as String?, !name.isEmpty
        else { return nil }
        return name
    }()

    /// Model identifier of this Mac, such as "MacBookPro18,3".
    private static let macModelIdentifier: String = {
        var size = 0
        sysctlbyname("hw.model", nil, &size, nil, 0)
        var model = [UInt8](repeating: 0, count: size)
        guard sysctlbyname("hw.model", &model, &size, nil, 0) == 0 else { return "" }
        return String(decoding: model.prefix { $0 != 0 }, as: UTF8.self)
    }()
}

extension DeviceKind {
    /// SF Symbol of this kind of device.
    var symbolName: String {
        switch self {
        case .mac: "laptopcomputer"
        case .iPhone: "iphone"
        case .iPad: "ipad"
        case .iPod: "ipodtouch"
        case .appleTv: "appletv"
        case .appleWatch: "applewatch"
        case .visionPro: "visionpro"
        case .unknown: "questionmark.square.dashed"
        }
    }
}
