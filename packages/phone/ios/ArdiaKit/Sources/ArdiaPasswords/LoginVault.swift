import Foundation

public struct LiveEntry: Codable, Sendable, Equatable, Hashable {
  public var version: String
  public var origin: String

  public init(version: String, origin: String) {
    self.version = version
    self.origin = origin
  }
}

public struct MirrorManifest: Codable, Sendable, Equatable {
  public static let mostBytes = 4 << 20

  public var generation: Int
  public var connection: String
  public var live: [String: LiveEntry]

  public init(generation: Int, connection: String, live: [String: LiveEntry] = [:]) {
    self.generation = generation
    self.connection = connection
    self.live = live
  }

  public func isLive(_ item: VaultItem) -> Bool {
    live[item.id] == LiveEntry(version: item.version, origin: item.origin)
  }

  public func ids(origin: String) -> [String] {
    live.compactMap { $0.value.origin == origin ? $0.key : nil }.sorted()
  }

  public var encoded: Data? {
    guard let data = try? JSONEncoder().encode(self), data.count <= Self.mostBytes else { return nil }
    return data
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
  func item(id: String, version: String) throws -> VaultItem?
  func add(_ item: VaultItem, secret: inout Data) throws
  func delete(id: String, version: String) throws
  func deleteAllItems() throws
}

extension LoginVault {
  public func liveItem(id: String, in manifest: MirrorManifest) -> VaultItem? {
    guard let entry = manifest.live[id], let item = (try? item(id: id, version: entry.version)) ?? nil, manifest.isLive(item), item.isWellFormed else { return nil }
    return item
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
    guard let manifest, manifest.isLive(item) else { return false }
    guard item.isWellFormed, item.id == recordId, username.map({ $0 == item.username }) ?? true else { return false }
    return secret.generation == manifest.generation && secret.version == item.version
  }
}
