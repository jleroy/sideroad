import Foundation

/// An Apple Account saved on this Mac. Its token is in the Keychain
/// (`SecretStore`), the rest in the user defaults.
struct Account: Identifiable, Hashable {
    /// Identifier of the account for Apple (`adsid`), which never changes.
    let id: String
    /// Canonical name of the account for Apple (`acname`), usually its
    /// primary email address.
    var canonicalName: String
    var firstName: String
    /// Teams of the account, sorted by name.
    var teams: [TeamInfo]
    /// When the teams were last asked to Apple.
    var teamsUpdatedAt: Date

    init(
        id: String,
        canonicalName: String,
        firstName: String,
        teams: [TeamInfo],
        teamsUpdatedAt: Date
    ) {
        self.id = id
        self.canonicalName = canonicalName
        self.firstName = firstName
        self.teams = teams.sorted {
            $0.name.localizedStandardCompare($1.name) == .orderedAscending
        }
        self.teamsUpdatedAt = teamsUpdatedAt
    }

    /// First name, or the account name when Apple didn't give one.
    var displayName: String {
        firstName.isEmpty ? canonicalName : firstName
    }
}

/// A team of an account, chosen to sign apps.
struct TeamChoice: Hashable {
    /// `adsid` of the account.
    let accountID: String
    let teamID: String
}

/// The accounts as saved in the user defaults: a JSON object of the
/// accounts by `adsid`, with their teams by ID.
enum SavedAccounts {
    private struct SavedAccount: Codable {
        var canonicalName: String
        var firstName: String
        var teamsUpdatedAt: Date
        var teams: [String: SavedTeam]
    }

    private struct SavedTeam: Codable {
        var name: String
        var isFree: Bool
    }

    /// The accounts, sorted by name.
    static func decode(_ data: Data) throws -> [Account] {
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .iso8601
        return try decoder.decode([String: SavedAccount].self, from: data)
            .map { id, saved in
                Account(
                    id: id,
                    canonicalName: saved.canonicalName,
                    firstName: saved.firstName,
                    teams: saved.teams.map { teamID, team in
                        TeamInfo(id: teamID, name: team.name, isFree: team.isFree)
                    },
                    teamsUpdatedAt: saved.teamsUpdatedAt
                )
            }
            .sorted {
                $0.canonicalName.localizedStandardCompare($1.canonicalName) == .orderedAscending
            }
    }

    static func encode(_ accounts: [Account]) throws -> Data {
        let saved = Dictionary(uniqueKeysWithValues: accounts.map { account in
            (account.id, SavedAccount(
                canonicalName: account.canonicalName,
                firstName: account.firstName,
                teamsUpdatedAt: account.teamsUpdatedAt,
                teams: Dictionary(uniqueKeysWithValues: account.teams.map { team in
                    (team.id, SavedTeam(name: team.name, isFree: team.isFree))
                })
            ))
        })
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .iso8601
        encoder.outputFormatting = .sortedKeys
        return try encoder.encode(saved)
    }
}
