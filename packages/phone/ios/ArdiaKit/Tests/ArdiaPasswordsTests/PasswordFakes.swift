import CryptoKit
import Foundation
import JavaScriptCore
@testable import ArdiaPasswords

final class EventLog: @unchecked Sendable {
  private let lock = NSLock()
  private var seen: [String] = []
  var events: [String] { lock.withLock { seen } }
  func add(_ event: String) { lock.withLock { seen.append(event) } }
  func index(_ prefix: String) -> Int? { events.firstIndex { $0.hasPrefix(prefix) } }
  func lastIndex(_ prefix: String) -> Int? { events.lastIndex { $0.hasPrefix(prefix) } }
  func count(_ prefix: String) -> Int { events.filter { $0.hasPrefix(prefix) }.count }
}

final class MemoryStore: LoginStore, @unchecked Sendable {
  private let lock = NSLock()
  let events: EventLog
  private var storedState: LoginsState?
  private var storedKey: (Data, KeyTag)?
  var failing: Set<String> = []
  var transient = false
  var hasPasscode = true

  init(events: EventLog = EventLog()) {
    self.events = events
  }

  var state: LoginsState? { lock.withLock { storedState } }
  var keyTagStored: KeyTag? { lock.withLock { storedKey?.1 } }

  func readState() -> StoreRead<LoginsState> {
    lock.withLock {
      if transient { return .unavailable }
      guard let storedState else { return .missing }
      return storedState.isWellFormed ? .value(storedState) : .malformed
    }
  }

  func addState(_ state: LoginsState) throws {
    try lock.withLock {
      guard hasPasscode, !failing.contains("addState"), storedState == nil else { throw StoreFailure(-1) }
      storedState = state
      events.add("add state")
    }
  }

  func updateState(_ state: LoginsState) throws {
    try lock.withLock {
      guard !failing.contains("updateState"), storedState != nil else { throw StoreFailure(-1) }
      storedState = state
      events.add("update state")
    }
  }

  func addKey(_ key: inout Data, tag: KeyTag) throws {
    defer { VaultSecrets.wipe(&key) }
    let copy = Data(key)
    try lock.withLock {
      guard hasPasscode, !failing.contains("addKey"), storedKey == nil else { throw StoreFailure(-1) }
      storedKey = (copy, tag)
      events.add("add key")
    }
  }

  func keyTag() -> StoreRead<KeyTag> {
    lock.withLock {
      if transient { return .unavailable }
      return storedKey.map { .value($0.1) } ?? .missing
    }
  }

  func readKey(authenticatedWith context: AnyObject) -> KeyRead {
    lock.withLock {
      events.add("read key")
      if failing.contains("readKeyCancelled") { return .cancelled }
      guard let storedKey else { return .missing }
      return .key(Data(storedKey.0), storedKey.1)
    }
  }

  func deleteAll() throws {
    try lock.withLock {
      events.add("delete all")
      guard !failing.contains("deleteAll") else { throw StoreFailure(-3) }
      storedState = nil
      storedKey = nil
    }
  }

  func forceState(_ state: LoginsState?) { lock.withLock { storedState = state } }
}

final class FakeRegistry: IdentityRegistry, @unchecked Sendable {
  private let lock = NSLock()
  private var stored: Set<LoginIdentity> = []
  var state: Bool? = true
  var failsRemoveAll = false
  let events: EventLog

  init(events: EventLog = EventLog()) {
    self.events = events
  }

  var identities: Set<LoginIdentity> { lock.withLock { stored } }

  func providerState() async -> Bool? { lock.withLock { state } }

  func replace(with identities: [LoginIdentity]) async throws {
    lock.withLock {
      stored = Set(identities)
      events.add("replace \(identities.count)")
    }
  }

  func remove(_ identities: [LoginIdentity]) async throws {
    lock.withLock { stored.subtract(identities) }
  }

  func removeAll() async throws {
    try lock.withLock {
      if failsRemoveAll { throw StoreFailure(-2) }
      stored = []
      events.add("remove all")
    }
  }
}

final class CountLog: @unchecked Sendable {
  private let lock = NSLock()
  private var seen: [MirrorCount] = []
  var counts: [MirrorCount] { lock.withLock { seen } }
  func note(_ count: MirrorCount) { lock.withLock { seen.append(count) } }
}

enum TestSealer {
  static let key = Data((0..<32).map { UInt8($0 * 7 & 0xFF) })

  static func seal(_ password: String, origin: String, username: String, key: Data = key) -> String {
    let payload = Data(password.utf8)
    var plain = withUnsafeBytes(of: UInt32(payload.count).bigEndian) { Data($0) } + payload
    plain.append(Data(count: (32 - plain.count % 32) % 32))
    let nonce = try! AES.GCM.Nonce(data: Data(SHA256.hash(data: Data("\(origin)\n\(username)\n\(password)".utf8))).prefix(12))
    let box = try! AES.GCM.seal(plain, using: SymmetricKey(data: key), nonce: nonce, authenticating: SealedPassword.associatedData(origin: origin, username: username))
    return (Data([1]) + box.nonce + box.ciphertext + box.tag).base64EncodedString()
  }
}

enum RepoFiles {
  static var root: URL {
    var url = URL(filePath: #filePath)
    while url.path != "/" {
      url.deleteLastPathComponent()
      if FileManager.default.fileExists(atPath: url.appending(path: "scripts/security/hostile-inputs.mjs").path) { return url }
    }
    fatalError("no repository root above \(#filePath)")
  }

  static func json(_ path: String) -> [String: Any] {
    let data = try! Data(contentsOf: root.appending(path: path))
    return try! JSONSerialization.jsonObject(with: data) as! [String: Any]
  }
}

enum HostileCorpus {
  static let strings: [String] = {
    let source = (try? String(contentsOf: RepoFiles.root.appending(path: "scripts/security/hostile-inputs.mjs"), encoding: .utf8)) ?? ""
    let script = source.replacingOccurrences(of: "export const ", with: "var ").replacingOccurrences(of: "export function ", with: "function ")
    let context = JSContext()!
    context.evaluateScript(script)
    let values = context.evaluateScript("HOSTILE_STRINGS.map((entry) => entry.value)")?.toArray() as? [String] ?? []
    precondition(values.count > 50, "the shared hostile corpus did not load")
    return values
  }()
}
