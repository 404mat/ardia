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

public struct ProfileLogins: Sendable, Equatable {
  public var owner: String
  public var ownerName: String
  public var logins: [SyncedLoginInput]

  public init(owner: String, ownerName: String, logins: [SyncedLoginInput]) {
    self.owner = owner
    self.ownerName = ownerName
    self.logins = logins
  }
}

public struct LoginRecord: Sendable, Equatable, Hashable {
  public let id: String
  public let origin: String
  public let username: String
  public let sealed: String
  public let profile: String

  public var sealedDigest: String { LoginRecord.digest(sealed) }

  static func digest(_ text: String) -> String {
    SHA256.hash(data: Data(text.utf8)).map { String(format: "%02x", $0) }.joined()
  }
}

public enum LoginRecords {
  public static let mostRecords = 5000
  public static let longestUsername = 512
  public static let longestSealed = 8192
  public static let longestOwner = 64
  public static let longestProfileName = 64

  public static func collect(_ profiles: [ProfileLogins]) -> [LoginRecord] {
    var seen = Set<String>()
    var out: [LoginRecord] = []
    for profile in profiles {
      guard isOwner(profile.owner) else { continue }
      let name = displayName(profile.ownerName)
      for login in profile.logins {
        guard out.count < mostRecords else { return out }
        guard LoginOrigin.fillable(login.origin), usernameFits(login.username), !login.sealed.isEmpty, login.sealed.utf8.count <= longestSealed else { continue }
        let id = recordId(owner: profile.owner, origin: login.origin, username: login.username)
        guard seen.insert(id).inserted else { continue }
        out.append(LoginRecord(id: id, origin: login.origin, username: login.username, sealed: login.sealed, profile: name))
      }
    }
    return out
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

  static func isOwner(_ owner: String) -> Bool {
    (1...longestOwner).contains(owner.utf8.count) && owner.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x7A).contains($0) || (0x41...0x5A).contains($0) || $0 == 0x2D || $0 == 0x5F }
  }

  public static func usernameFits(_ username: String) -> Bool {
    username.utf8.count <= longestUsername && !username.unicodeScalars.contains(where: isRefusedScalar)
  }

  public static func displayName(_ name: String) -> String {
    let kept = String(String.UnicodeScalarView(name.unicodeScalars.map { isRefusedScalar($0) ? " " : $0 }))
    let words = kept.split(whereSeparator: \.isWhitespace).joined(separator: " ")
    return words.isEmpty ? "Profile" : String(words.prefix(longestProfileName))
  }

  static func isRefusedScalar(_ scalar: Unicode.Scalar) -> Bool {
    if scalar.value == 0x200D { return false }
    switch scalar.properties.generalCategory {
    case .control, .format, .lineSeparator, .paragraphSeparator, .surrogate, .privateUse, .unassigned: return true
    default: return false
    }
  }
}
