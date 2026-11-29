import Foundation
import Security

public enum ControlConsentKey: String, CaseIterable {
  case cliControl
  case allowJavaScriptFromAppleEvents
}

public struct ControlConsentRecord: Equatable {
  public var granted: [ControlConsentKey: Bool]
  public var at: Double

  public static let empty = ControlConsentRecord(granted: [:], at: 0)

  public init(granted: [ControlConsentKey: Bool], at: Double) {
    self.granted = granted.filter { $0.value }
    self.at = at
  }

  public func allows(_ key: ControlConsentKey) -> Bool { granted[key] == true }

  public init?(data: Data) {
    guard let object = try? JSONSerialization.jsonObject(with: data) as? [String: Any], object["version"] as? Int == 1 else { return nil }
    var granted: [ControlConsentKey: Bool] = [:]
    for key in ControlConsentKey.allCases {
      guard let value = object[key.rawValue] else { continue }
      guard let flag = value as? Bool, CFGetTypeID(value as CFTypeRef) == CFBooleanGetTypeID() else { return nil }
      granted[key] = flag
    }
    self.init(granted: granted, at: (object["at"] as? Double) ?? 0)
  }

  public var data: Data {
    var object: [String: Any] = ["version": 1, "at": at]
    for key in ControlConsentKey.allCases { object[key.rawValue] = allows(key) }
    return (try? JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])) ?? Data()
  }
}

public struct ControlConsentFailure: Error, Equatable {
  public let reason: String
  public init(_ reason: String) { self.reason = reason }
}

public protocol ControlConsentStore {
  var kind: String { get }
  func load() -> Result<ControlConsentRecord, ControlConsentFailure>
  func save(_ record: ControlConsentRecord) -> ControlConsentFailure?
}

public struct KeychainConsentStore: ControlConsentStore {
  public static let service = "Ardia Control Consent"

  public let account: String
  public let dataProtection: Bool
  public var kind: String { "keychain" }

  public init(account: String, dataProtection: Bool) {
    self.account = account
    self.dataProtection = dataProtection
  }

  private var query: [String: Any] {
    var query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Self.service, kSecAttrAccount as String: account]
    if dataProtection { query[kSecUseDataProtectionKeychain as String] = true }
    return query
  }

  private var quiet: [String: Any] {
    var query = query
    query[kSecUseAuthenticationUI as String] = kSecUseAuthenticationUIFail
    return query
  }

  public func load() -> Result<ControlConsentRecord, ControlConsentFailure> {
    var read = quiet
    read[kSecReturnData as String] = true
    read[kSecMatchLimit as String] = kSecMatchLimitOne
    var item: CFTypeRef?
    let status = SecItemCopyMatching(read as CFDictionary, &item)
    if status == errSecItemNotFound { return .success(.empty) }
    guard status == errSecSuccess else { return .failure(ControlConsentFailure("the keychain refused the consent record (status \(status))")) }
    guard let data = item as? Data, let record = ControlConsentRecord(data: data) else { return .failure(ControlConsentFailure("the keychain's consent record is unreadable")) }
    return .success(record)
  }

  public func save(_ record: ControlConsentRecord) -> ControlConsentFailure? {
    let data = record.data
    guard !data.isEmpty else { return ControlConsentFailure("the consent record couldn't be encoded") }
    let status = SecItemUpdate(quiet as CFDictionary, [kSecValueData as String: data] as CFDictionary)
    if status == errSecSuccess { return nil }
    guard status == errSecItemNotFound else { return ControlConsentFailure("the keychain refused the consent record (status \(status))") }
    var add = query
    add[kSecValueData as String] = data
    add[kSecAttrLabel as String] = "Ardia control consent"
    if dataProtection { add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly }
    let added = SecItemAdd(add as CFDictionary, nil)
    return added == errSecSuccess ? nil : ControlConsentFailure("the keychain refused the consent record (status \(added))")
  }
}

public struct FileConsentStore: ControlConsentStore {
  public static let fileName = "control-consent.json"

  public let url: URL
  public var kind: String { "testFile" }

  public init(directory: URL) { url = directory.appendingPathComponent(Self.fileName) }

  public func load() -> Result<ControlConsentRecord, ControlConsentFailure> {
    guard FileManager.default.fileExists(atPath: url.path) else { return .success(.empty) }
    guard let data = try? Data(contentsOf: url), let record = ControlConsentRecord(data: data) else { return .failure(ControlConsentFailure("\(Self.fileName) is unreadable")) }
    return .success(record)
  }

  public func save(_ record: ControlConsentRecord) -> ControlConsentFailure? {
    do {
      try FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
      try record.data.write(to: url, options: .atomic)
      try FileManager.default.setAttributes([.posixPermissions: 0o600], ofItemAtPath: url.path)
      return nil
    } catch {
      return ControlConsentFailure("\(Self.fileName) couldn't be written")
    }
  }
}

public final class ControlConsentBook {
  private let store: ControlConsentStore?
  private let unavailable: String
  private let lock = NSLock()
  private let now: () -> Date

  public init(store: ControlConsentStore?, unavailable: String = "no consent store", now: @escaping () -> Date = Date.init) {
    self.store = store
    self.unavailable = unavailable
    self.now = now
  }

  public func read() -> [String: Any] {
    lock.lock()
    defer { lock.unlock() }
    return answer(current())
  }

  public func write(_ grant: [String: Any]) -> [String: Any] {
    var wanted: [ControlConsentKey: Bool] = [:]
    for (name, value) in grant {
      guard let key = ControlConsentKey(rawValue: name) else { return ["status": "refused", "reason": "\(name) isn't a control consent"] }
      guard let flag = value as? Bool, CFGetTypeID(value as CFTypeRef) == CFBooleanGetTypeID() else { return ["status": "refused", "reason": "\(name) must be true or false"] }
      wanted[key] = flag
    }
    lock.lock()
    defer { lock.unlock() }
    guard let store else { return ["status": "unavailable", "reason": unavailable] }
    guard case .success(let before) = current() else { return answer(current()) }
    var granted = before.granted
    for (key, flag) in wanted { granted[key] = flag }
    let record = ControlConsentRecord(granted: granted, at: now().timeIntervalSince1970 * 1000)
    if record.granted == before.granted, before.at > 0 { return answer(.success(before)) }
    if let failure = store.save(record) { return ["status": "unavailable", "reason": failure.reason] }
    return answer(current())
  }

  private func current() -> Result<ControlConsentRecord, ControlConsentFailure> {
    guard let store else { return .failure(ControlConsentFailure(unavailable)) }
    return store.load()
  }

  private func answer(_ result: Result<ControlConsentRecord, ControlConsentFailure>) -> [String: Any] {
    switch result {
    case .failure(let failure): return ["status": "unavailable", "reason": failure.reason]
    case .success(let record):
      var out: [String: Any] = ["status": "ok", "store": store?.kind ?? "keychain", "recorded": record.at > 0]
      for key in ControlConsentKey.allCases { out[key.rawValue] = record.allows(key) }
      return out
    }
  }
}
