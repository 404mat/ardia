import Foundation

public struct MirrorManifest: Codable, Sendable, Equatable {
  public var enabled: Bool
  public var generation: Int
  public var connection: String
  public var registered: Bool
  public var versions: [String: String]

  public init(enabled: Bool, generation: Int, connection: String, registered: Bool = false, versions: [String: String]) {
    self.enabled = enabled
    self.generation = generation
    self.connection = connection
    self.registered = registered
    self.versions = versions
  }

  public func isLive(_ item: VaultItem) -> Bool {
    enabled && versions[item.id] == item.version
  }
}

public struct VaultItem: Codable, Sendable, Equatable, Hashable {
  public var id: String
  public var version: String
  public var owner: String
  public var origin: String
  public var username: String
  public var profile: String
  public var sealedDigest: String

  public init(id: String, version: String, owner: String, origin: String, username: String, profile: String, sealedDigest: String) {
    self.id = id
    self.version = version
    self.owner = owner
    self.origin = origin
    self.username = username
    self.profile = profile
    self.sealedDigest = sealedDigest
  }

  public var isWellFormed: Bool {
    LoginRecords.isRecordId(id) && UUID(uuidString: version) != nil && LoginRecords.isOwner(owner) && LoginOrigin.fillable(origin)
      && LoginRecords.usernameFits(username) && !profile.isEmpty && profile.utf8.count <= LoginRecords.longestProfileNameBytes
      && sealedDigest.utf8.count == 64 && (try? JSONEncoder().encode(self)).map { $0.count <= VaultItem.mostEncodedBytes } == true
  }

  public static let mostEncodedBytes = 4096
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
  func items(origin: String) throws -> [VaultItem]
  func item(id: String, version: String) throws -> VaultItem?
  func add(_ item: VaultItem, secret: inout Data) throws
  func delete(id: String, version: String) throws
  func deleteAllItems() throws
}

extension LoginVault {
  public func items(origin: String) throws -> [VaultItem] {
    try items().filter { $0.origin == origin }
  }

  public func item(id: String, version: String) throws -> VaultItem? {
    try items().first { $0.id == id && $0.version == version }
  }
}

public enum VaultSecrets {
  public static let longestPassword = 4096
  public static let mostItemBytes = 16384

  public static func encode(_ secret: VaultSecret) -> Data? {
    guard !secret.password.isEmpty, secret.password.utf8.count <= longestPassword, let data = try? JSONEncoder().encode(secret), decode(data) != nil else { return nil }
    return data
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
  public static func handOver(requestOrigin: String?, recordId: String, username: String? = nil, item: VaultItem, secret: VaultSecret, manifest: MirrorManifest?) -> Bool {
    guard let requestOrigin, LoginOrigin.fillable(requestOrigin), item.origin == requestOrigin else { return false }
    guard let manifest, manifest.enabled, manifest.versions[recordId] == item.version else { return false }
    guard item.isWellFormed, item.id == recordId, username.map({ $0 == item.username }) ?? true else { return false }
    return secret.generation == manifest.generation && secret.version == item.version
  }
}
