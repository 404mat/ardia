import Foundation
#if canImport(LocalAuthentication)
import LocalAuthentication
#endif

public struct MirrorManifest: Codable, Sendable, Equatable {
  public var enabled: Bool
  public var generation: Int
  public var versions: [String: String]

  public init(enabled: Bool, generation: Int, versions: [String: String]) {
    self.enabled = enabled
    self.generation = generation
    self.versions = versions
  }

  public static let revoked = MirrorManifest(enabled: false, generation: 0, versions: [:])

  public func isLive(_ item: VaultItem) -> Bool {
    enabled && versions[item.id] == item.version
  }
}

public struct VaultItem: Codable, Sendable, Equatable, Hashable {
  public var id: String
  public var version: String
  public var origin: String
  public var username: String
  public var profile: String
  public var sealedDigest: String

  public init(id: String, version: String, origin: String, username: String, profile: String, sealedDigest: String) {
    self.id = id
    self.version = version
    self.origin = origin
    self.username = username
    self.profile = profile
    self.sealedDigest = sealedDigest
  }

  public var isWellFormed: Bool {
    LoginRecords.isRecordId(id) && UUID(uuidString: version) != nil && LoginOrigin.fillable(origin) && LoginRecords.usernameFits(username)
      && profile.utf8.count <= LoginRecords.longestProfileName * 4 && sealedDigest.utf8.count == 64
  }
}

public struct VaultSecret: Codable, Sendable {
  public var generation: Int
  public var version: String
  public var password: String

  public init(generation: Int, version: String, password: String) {
    self.generation = generation
    self.version = version
    self.password = password
  }

  enum CodingKeys: String, CodingKey {
    case generation = "g"
    case version = "v"
    case password = "p"
  }
}

public enum VaultFailure: Error, Equatable {
  case cancelled
  case missing
  case refused(Int32)
}

public protocol LoginVault: Sendable {
  func manifest() throws -> MirrorManifest?
  func writeManifest(_ manifest: MirrorManifest) throws
  func removeManifest() throws
  func items() throws -> [VaultItem]
  func add(_ item: VaultItem, secret: inout Data) throws
  func delete(id: String, version: String) throws
  func deleteAllItems() throws
}

public enum VaultSecrets {
  public static let longestPassword = 4096
  public static let mostItemBytes = 16384

  public static func encode(_ secret: VaultSecret) -> Data? {
    guard !secret.password.isEmpty, secret.password.utf8.count <= longestPassword else { return nil }
    return try? JSONEncoder().encode(secret)
  }

  public static func decode(_ data: Data) -> VaultSecret? {
    guard data.count <= mostItemBytes, let secret = try? JSONDecoder().decode(VaultSecret.self, from: data) else { return nil }
    guard !secret.password.isEmpty, secret.password.utf8.count <= longestPassword else { return nil }
    return secret
  }

  public static func wipe(_ data: inout Data) {
    data.withUnsafeMutableBytes { bytes in
      guard let base = bytes.baseAddress else { return }
      memset_s(base, bytes.count, 0, bytes.count)
    }
    data = Data()
  }
}

public enum CredentialCheck {
  public static func handOver(identity: (recordId: String, origin: String, username: String), item: VaultItem, secret: VaultSecret, manifest: MirrorManifest?) -> Bool {
    guard let manifest, manifest.enabled, manifest.versions[identity.recordId] == item.version else { return false }
    guard item.isWellFormed, item.id == identity.recordId, item.origin == identity.origin, item.username == identity.username else { return false }
    return secret.generation == manifest.generation && secret.version == item.version
  }
}
