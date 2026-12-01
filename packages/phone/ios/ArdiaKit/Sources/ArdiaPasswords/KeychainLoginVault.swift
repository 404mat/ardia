import Foundation
import Security

public struct KeychainLoginVault: LoginVault {
  public static let groupInfoKey = "ArdiaLoginsAccessGroup"
  static let itemService = "com.ardia.browser.ios.logins"
  static let manifestService = "com.ardia.browser.ios.logins.manifest"
  static let manifestAccount = "manifest"

  public let accessGroup: String

  public init(accessGroup: String) {
    self.accessGroup = accessGroup
  }

  public static func fromBundle(_ bundle: Bundle = .main) -> KeychainLoginVault? {
    guard let group = bundle.object(forInfoDictionaryKey: groupInfoKey) as? String, group.hasSuffix(".com.ardia.browser.ios.logins") || group == "com.ardia.browser.ios.logins" else { return nil }
    return KeychainLoginVault(accessGroup: group)
  }

  private func base(_ service: String) -> [String: Any] {
    [
      kSecClass as String: kSecClassGenericPassword,
      kSecAttrService as String: service,
      kSecAttrAccessGroup as String: accessGroup,
      kSecAttrSynchronizable as String: false,
      kSecUseDataProtectionKeychain as String: true,
    ]
  }

  public func manifest() throws -> MirrorManifest? {
    var query = base(Self.manifestService)
    query[kSecAttrAccount as String] = Self.manifestAccount
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return nil }
    guard status == errSecSuccess, let data = found as? Data, data.count <= 1 << 20 else { throw VaultFailure.refused(status) }
    return try? JSONDecoder().decode(MirrorManifest.self, from: data)
  }

  public func writeManifest(_ manifest: MirrorManifest) throws {
    let data = try JSONEncoder().encode(manifest)
    var query = base(Self.manifestService)
    query[kSecAttrAccount as String] = Self.manifestAccount
    let updated = SecItemUpdate(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
    if updated == errSecSuccess { return }
    guard updated == errSecItemNotFound else { throw VaultFailure.refused(updated) }
    var add = query
    add[kSecValueData as String] = data
    add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly
    let status = SecItemAdd(add as CFDictionary, nil)
    guard status == errSecSuccess else { throw VaultFailure.refused(status) }
  }

  public func removeManifest() throws {
    var query = base(Self.manifestService)
    query[kSecAttrAccount as String] = Self.manifestAccount
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw VaultFailure.refused(status) }
  }

  public func items() throws -> [VaultItem] {
    try attributes(base(Self.itemService), limit: LoginRecords.mostRecords * 2)
  }

  public func items(origin: String) throws -> [VaultItem] {
    guard LoginOrigin.fillable(origin) else { return [] }
    var query = base(Self.itemService)
    query[kSecAttrLabel as String] = origin
    return try attributes(query, limit: LoginPicker.mostRows).filter { $0.origin == origin }
  }

  public func item(id: String, version: String) throws -> VaultItem? {
    guard LoginRecords.isRecordId(id), UUID(uuidString: version) != nil else { return nil }
    var query = base(Self.itemService)
    query[kSecAttrAccount as String] = Self.account(id, version)
    return try attributes(query, limit: 1).first { $0.id == id && $0.version == version }
  }

  private func attributes(_ base: [String: Any], limit: Int) throws -> [VaultItem] {
    var query = base
    query[kSecReturnAttributes as String] = true
    query[kSecMatchLimit as String] = limit == 1 ? kSecMatchLimitOne : kSecMatchLimitAll
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    if status == errSecItemNotFound { return [] }
    guard status == errSecSuccess, let rows = (found as? [[String: Any]]) ?? (found as? [String: Any]).map({ [$0] }) else { throw VaultFailure.refused(status) }
    return rows.prefix(limit).compactMap { row in
      guard let generic = row[kSecAttrGeneric as String] as? Data, generic.count <= VaultItem.mostEncodedBytes,
            let item = try? JSONDecoder().decode(VaultItem.self, from: generic),
            row[kSecAttrAccount as String] as? String == Self.account(item.id, item.version)
      else { return nil }
      return item
    }
  }

  public func add(_ item: VaultItem, secret: inout Data) throws {
    defer { VaultSecrets.wipe(&secret) }
    var error: Unmanaged<CFError>?
    guard let access = SecAccessControlCreateWithFlags(nil, kSecAttrAccessibleWhenPasscodeSetThisDeviceOnly, .userPresence, &error) else {
      throw VaultFailure.refused(errSecParam)
    }
    var query = base(Self.itemService)
    query[kSecAttrAccount as String] = Self.account(item.id, item.version)
    guard item.isWellFormed else { throw VaultFailure.refused(errSecParam) }
    query[kSecAttrGeneric as String] = try JSONEncoder().encode(item)
    query[kSecAttrLabel as String] = item.origin
    query[kSecAttrAccessControl as String] = access
    query[kSecValueData as String] = secret
    let status = SecItemAdd(query as CFDictionary, nil)
    guard status == errSecSuccess else { throw VaultFailure.refused(status) }
  }

  public func delete(id: String, version: String) throws {
    var query = base(Self.itemService)
    query[kSecAttrAccount as String] = Self.account(id, version)
    let status = SecItemDelete(query as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw VaultFailure.refused(status) }
  }

  public func deleteAllItems() throws {
    let status = SecItemDelete(base(Self.itemService) as CFDictionary)
    guard status == errSecSuccess || status == errSecItemNotFound else { throw VaultFailure.refused(status) }
  }

  public func secret(for item: VaultItem, authenticatedWith context: AnyObject) throws -> VaultSecret {
    var query = base(Self.itemService)
    query[kSecAttrAccount as String] = Self.account(item.id, item.version)
    query[kSecReturnData as String] = true
    query[kSecMatchLimit as String] = kSecMatchLimitOne
    query[kSecUseAuthenticationContext as String] = context
    var found: CFTypeRef?
    let status = SecItemCopyMatching(query as CFDictionary, &found)
    switch status {
    case errSecSuccess: break
    case errSecUserCanceled: throw VaultFailure.cancelled
    case errSecItemNotFound: throw VaultFailure.missing
    default: throw VaultFailure.refused(status)
    }
    guard var data = found as? Data else { throw VaultFailure.missing }
    defer { VaultSecrets.wipe(&data) }
    guard let secret = VaultSecrets.decode(data) else { throw VaultFailure.missing }
    return secret
  }

  static func account(_ id: String, _ version: String) -> String { "\(id).\(version)" }
}
