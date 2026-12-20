import Foundation

/// An Apple Account saved on this Mac. Its token is in the Keychain
/// (`SecretStore`), the rest in the user defaults.
struct Account: Codable, Identifiable, Hashable {
    /// Identifier of the account for Apple (`adsid`), which never changes.
    let id: String
    /// Canonical name of the account, usually its primary email address.
    var name: String
    var firstName: String
    /// Teams of the account, in Apple's order.
    var teams: [TeamInfo]
    /// Team chosen to sign apps; `nil` for the first team.
    var selectedTeamID: String?

    /// First name, or the account name when Apple didn't give one.
    var displayName: String {
        firstName.isEmpty ? name : firstName
    }

    /// Team used to sign apps: the chosen one, or else the first team.
    var signingTeamID: String? {
        selectedTeamID ?? teams.first?.id
    }
}

extension TeamInfo: Codable {
    private enum CodingKeys: String, CodingKey {
        case id, name, isFree
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        self.init(
            id: try container.decode(String.self, forKey: .id),
            name: try container.decode(String.self, forKey: .name),
            isFree: try container.decode(Bool.self, forKey: .isFree)
        )
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(id, forKey: .id)
        try container.encode(name, forKey: .name)
        try container.encode(isFree, forKey: .isFree)
    }
}
