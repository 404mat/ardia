import CryptoKit
import Foundation

public struct SyncedLoginInput: Sendable, Equatable {
  public var origin: String
  public var username: String
  public var sealed: String

  public init(origin: String, username: String, sealed: String) {
    self.origin = origin
    self.username = username
    self.sealed = sealed
  }
}

public struct LoginKeyInput: Sendable, Equatable {
  public var origin: String
  public var username: String

  public init(origin: String, username: String) {
    self.origin = origin
    self.username = username
  }
}

public struct OwnerLogins: Sendable, Equatable {
  public var owner: String
  public var ownerName: String
  public var complete: Bool
  public var present: [LoginKeyInput]
  public var logins: [SyncedLoginInput]

  public init(owner: String, ownerName: String, complete: Bool, present: [LoginKeyInput], logins: [SyncedLoginInput]) {
    self.owner = owner
    self.ownerName = ownerName
    self.complete = complete
    self.present = present
    self.logins = logins
  }
}

public struct LoginRecord: Sendable, Equatable, Hashable {
  public let id: String
  public let owner: String
  public let origin: String
  public let username: String
  public let sealed: String
  public let profile: String

  public var sealedDigest: String { LoginRecord.digest(sealed) }

  static func digest(_ text: String) -> String {
    SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
  }
}

public struct LoginSet: Sendable, Equatable {
  public var records: [LoginRecord]
  public var present: [String: Set<String>?]
  public var truncated: Bool

  public init(records: [LoginRecord], present: [String: Set<String>?], truncated: Bool = false) {
    self.records = records
    self.present = present
    self.truncated = truncated
  }

  public func removes(_ item: VaultItem) -> Bool {
    guard let entry = present[item.owner] else { return !truncated }
    guard let ids = entry else { return false }
    return !ids.contains(item.id)
  }
}

public enum LoginRecords {
  public static let mostRecords = 5000
  public static let mostEligible = 20000
  public static let mostPresent = 20000
  public static let mostOwners = 256
  public static let longestUsername = 512
  public static let longestSealed = 8192
  public static let longestOwner = 64
  public static let longestProfileNameBytes = 192
  public static let longestConnection = 128

  public static func collect(owners: [OwnerLogins]) -> LoginSet {
    var present: [String: Set<String>?] = [:]
    var seen = Set<String>()
    var records: [LoginRecord] = []
    var truncated = owners.count > mostOwners
    for owner in owners.prefix(mostOwners) where isOwner(owner.owner) && present[owner.owner] == nil {
      var ids: Set<String>? = nil
      if owner.complete, owner.present.count <= mostPresent {
        ids = Set(owner.present.map { recordId(owner: owner.owner, origin: $0.origin, username: $0.username) })
      } else {
        truncated = true
      }
      let name = displayName(owner.ownerName)
      for login in owner.logins {
        guard LoginOrigin.fillable(login.origin), usernameFits(login.username), !login.sealed.isEmpty, login.sealed.utf8.count <= longestSealed else { continue }
        let id = recordId(owner: owner.owner, origin: login.origin, username: login.username)
        ids?.insert(id)
        guard records.count < mostEligible else {
          truncated = true
          continue
        }
        guard seen.insert(id).inserted else { continue }
        records.append(LoginRecord(id: id, owner: owner.owner, origin: login.origin, username: login.username, sealed: login.sealed, profile: name))
      }
      present[owner.owner] = .some(ids)
    }
    return LoginSet(records: records, present: present, truncated: truncated)
  }

  public static func recordId(owner: String, origin: String, username: String) -> String {
    var bytes = Data("ardia.login.v1".utf8)
    for part in [owner, "pws:\(origin)\n\(username)"] {
      bytes.append(0)
      bytes.append(Data(part.utf8))
    }
    return SHA256.hash(data: bytes).map { String(format: "%02x", $0) }.joined()
  }

  public static func isRecordId(_ text: String) -> Bool {
    text.utf8.count == 64 && text.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x66).contains($0) }
  }

  public static func isOwner(_ owner: String) -> Bool {
    (1...longestOwner).contains(owner.utf8.count) && owner.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x7A).contains($0) || (0x41...0x5A).contains($0) || $0 == 0x2D || $0 == 0x5F }
  }

  public static func isConnection(_ text: String) -> Bool {
    (1...longestConnection).contains(text.utf8.count) && text.utf8.allSatisfy { (0x21...0x7E).contains($0) }
  }

  public static func usernameFits(_ username: String) -> Bool {
    username.utf8.count <= longestUsername && !username.unicodeScalars.contains(where: isRefusedScalar)
  }

  public static func displayName(_ name: String) -> String {
    let kept = String(String.UnicodeScalarView(name.unicodeScalars.map { isRefusedScalar($0) ? " " : $0 }))
    let words = kept.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    guard !words.isEmpty else { return "Profile" }
    var out = ""
    for character in words {
      guard out.utf8.count + String(character).utf8.count <= longestProfileNameBytes else { break }
      out.append(character)
    }
    return out.isEmpty ? "Profile" : out
  }

  static func isRefusedScalar(_ scalar: Unicode.Scalar) -> Bool {
    if scalar.value == 0x200D { return false }
    switch scalar.properties.generalCategory {
    case .control, .format, .lineSeparator, .paragraphSeparator, .surrogate, .privateUse, .unassigned: return true
    default: return false
    }
  }
}
