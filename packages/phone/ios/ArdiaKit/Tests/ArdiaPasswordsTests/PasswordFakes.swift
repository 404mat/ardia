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
}

final class MemoryVault: LoginVault, @unchecked Sendable {
  private let lock = NSLock()
  let events: EventLog
  private var storedManifest: MirrorManifest?
  private var stored: [String: (item: VaultItem, secret: Data)] = [:]
  var failsAdds = false
  var failsManifestWrites = false
  var failsDeleteAll = false
  var onDeleteAll: (() -> Void)?
  var hasPasscode = true
  var log: [String] { events.events }

  init(events: EventLog = EventLog()) {
    self.events = events
  }

  func manifest() throws -> MirrorManifest? { lock.withLock { storedManifest } }

  func writeManifest(_ manifest: MirrorManifest) throws {
    try lock.withLock {
      guard hasPasscode, !failsManifestWrites else { throw VaultFailure.refused(-1) }
      storedManifest = manifest
      events.add("manifest \(manifest.live.count)")
    }
  }

  func removeManifest() throws {
    lock.withLock {
      storedManifest = nil
      events.add("remove manifest")
    }
  }

  func items() throws -> [VaultItem] { lock.withLock { stored.values.map(\.item).sorted { $0.id < $1.id } } }

  func item(id: String, version: String) throws -> VaultItem? {
    lock.withLock {
      events.add("read \(id.prefix(6))")
      return stored["\(id).\(version)"]?.item
    }
  }

  func add(_ item: VaultItem, secret: inout Data) throws {
    defer { VaultSecrets.wipe(&secret) }
    let copy = Data(secret)
    try lock.withLock {
      guard hasPasscode, !failsAdds else { throw VaultFailure.refused(-1) }
      stored["\(item.id).\(item.version)"] = (item, copy)
      events.add("add \(item.username)")
    }
  }

  func delete(id: String, version: String) throws {
    lock.withLock {
      if stored.removeValue(forKey: "\(id).\(version)") != nil { events.add("delete \(id.prefix(6))") }
    }
  }

  func deleteAllItems() throws {
    onDeleteAll?()
    try lock.withLock {
      if failsDeleteAll { throw VaultFailure.refused(-3) }
      stored = [:]
      events.add("delete all")
    }
  }

  func secret(_ item: VaultItem) -> VaultSecret? {
    lock.withLock { stored["\(item.id).\(item.version)"].flatMap { VaultSecrets.decode($0.secret) } }
  }

  func password(origin: String, username: String) -> String? {
    guard let manifest = (try? manifest()) ?? nil, let item = try? items().first(where: { $0.origin == origin && $0.username == username && manifest.isLive($0) }) else { return nil }
    return secret(item)?.password
  }
}

final class FakeRegistry: IdentityRegistry, @unchecked Sendable {
  private let lock = NSLock()
  private var stored: Set<LoginIdentity> = []
  var state: Bool? = true
  var failsRemoveAll = false
  var during: (@Sendable (String) async -> Void)?
  let events: EventLog

  init(events: EventLog = EventLog()) {
    self.events = events
  }

  var identities: Set<LoginIdentity> { lock.withLock { stored } }

  func providerState() async -> Bool? { lock.withLock { state } }

  func replace(with identities: [LoginIdentity]) async throws {
    await during?("replace")
    lock.withLock {
      stored = Set(identities)
      events.add("replace \(identities.count)")
    }
  }

  func remove(_ identities: [LoginIdentity]) async throws {
    await during?("remove")
    lock.withLock {
      stored.subtract(identities)
      events.add("remove \(identities.count)")
    }
  }

  func removeAll() async throws {
    await during?("remove all")
    try lock.withLock {
      if failsRemoveAll { throw VaultFailure.refused(-2) }
      stored = []
      events.add("remove all")
    }
  }
}

final class MemoryFlag: CleanupFlag, @unchecked Sendable {
  private let lock = NSLock()
  private var pending = false
  func isPending() -> Bool { lock.withLock { pending } }
  func setPending(_ value: Bool) { lock.withLock { pending = value } }
}

final class CountLog: @unchecked Sendable {
  private let lock = NSLock()
  private var seen: [MirrorCount] = []
  var counts: [MirrorCount] { lock.withLock { seen } }
  func note(_ count: MirrorCount) { lock.withLock { seen.append(count) } }
}

enum HostileCorpus {
  static var repoRoot: URL {
    var url = URL(filePath: #filePath)
    while url.path != "/" {
      url.deleteLastPathComponent()
      if FileManager.default.fileExists(atPath: url.appending(path: "scripts/security/hostile-inputs.mjs").path) { return url }
    }
    fatalError("no scripts/security/hostile-inputs.mjs above \(#filePath)")
  }

  static let strings: [String] = {
    let source = (try? String(contentsOf: repoRoot.appending(path: "scripts/security/hostile-inputs.mjs"), encoding: .utf8)) ?? ""
    let script = source.replacingOccurrences(of: "export const ", with: "var ").replacingOccurrences(of: "export function ", with: "function ")
    let context = JSContext()!
    context.evaluateScript(script)
    let values = context.evaluateScript("HOSTILE_STRINGS.map((entry) => entry.value)")?.toArray() as? [String] ?? []
    precondition(values.count > 50, "the shared hostile corpus did not load")
    return values
  }()
}
