import ArdiaPasswords
import ArdiaShared
import ArdiaSyncCore
import Foundation
import JavaScriptCore
import Testing
@testable import ArdiaSync

final class TestLoginVault: LoginVault, @unchecked Sendable {
  private let lock = NSLock()
  private var stored: [String: (VaultItem, Data)] = [:]
  private var storedManifest: MirrorManifest?

  func manifest() throws -> MirrorManifest? { lock.withLock { storedManifest } }
  func writeManifest(_ manifest: MirrorManifest) throws { lock.withLock { storedManifest = manifest } }
  func removeManifest() throws { lock.withLock { storedManifest = nil } }
  func items() throws -> [VaultItem] { lock.withLock { stored.values.map(\.0) } }
  func add(_ item: VaultItem, secret: inout Data) throws {
    let copy = Data(secret)
    VaultSecrets.wipe(&secret)
    lock.withLock { stored["\(item.id).\(item.version)"] = (item, copy) }
  }
  func delete(id: String, version: String) throws { _ = lock.withLock { stored.removeValue(forKey: "\(id).\(version)") } }
  func deleteAllItems() throws { lock.withLock { stored = [:] } }

  func fillable() -> [String: String] {
    lock.withLock {
      guard let manifest = storedManifest else { return [:] }
      var out: [String: String] = [:]
      for (item, data) in stored.values where manifest.isLive(item) {
        out["\(item.origin) \(item.username) \(item.profile)"] = VaultSecrets.decode(data)?.password
      }
      return out
    }
  }
}

final class TestIdentityRegistry: IdentityRegistry, @unchecked Sendable {
  private let lock = NSLock()
  private var stored: Set<LoginIdentity> = []
  var identities: Set<LoginIdentity> { lock.withLock { stored } }
  func isEnabled() async -> Bool { true }
  func replace(with identities: [LoginIdentity]) async throws { lock.withLock { stored = Set(identities) } }
  func remove(_ identities: [LoginIdentity]) async throws { _ = lock.withLock { stored.subtract(identities) } }
  func removeAll() async throws { lock.withLock { stored = [] } }
}

@MainActor
@Suite struct SyncLoginsTests {
  static let personal = "personal000000000000000000"
  static let work = "work00000000000000000000000"
  static let linked = "linked0000000000000000000000"

  func seal(_ mac: FakeMac, _ origin: String, _ username: String, _ password: String, boundTo bound: String? = nil) throws -> String {
    let sealed = try mac.keys.sealPassword(password, origin: bound ?? origin, username: username)
    let value = try JSONSerialization.data(withJSONObject: ["o": origin, "u": username, "s": sealed])
    return String(decoding: value, as: UTF8.self)
  }

  func key(_ origin: String, _ username: String) -> String { "pws:\(origin)\n\(username)" }

  @Test func theMirrorFollowsTheMacsLoginsAndStopSyncingLeavesNothing() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    let mac = try FakeMac(folder: sandbox.folder, entropy: entropy)
    try mac.put("app", "dev:\(mac.device)", #"{"n":"MacBook Pro"}"#)
    try mac.put("app", "prof:\(Self.personal)", #"{"n":"Personal","c":"blue","i":null,"d":true}"#)
    try mac.put("app", "prof:\(Self.work)", #"{"n":"Work","c":"red","i":null,"d":false}"#)
    try mac.put("app", "prof:\(Self.linked)", #"{"n":"Linked","c":"green","i":null,"d":false}"#)
    try mac.put("app", "share:\(Self.linked)", "{\"o\":\"\(Self.personal)\"}")
    let p = "p:\(Self.personal)", w = "p:\(Self.work)"
    try mac.put(p, key("https://shop.example", "ada"), seal(mac, "https://shop.example", "ada", "shop-secret"))
    try mac.put(p, key("https://bank.example:8443", ""), seal(mac, "https://bank.example:8443", "", "bank-secret"))
    try mac.put(p, key("http://plain.example", "ada"), seal(mac, "http://plain.example", "ada", "plain-secret"))
    try mac.put(w, key("https://shop.example", "ada"), seal(mac, "https://shop.example", "ada", "work-secret"))
    try mac.put(w, key("https://swapped.example", "ada"), seal(mac, "https://swapped.example", "ada", "wrong-binding", boundTo: "https://other.example"))
    try mac.sync(["app", p, w, "p:\(Self.linked)"])

    let service = SyncService(directory: sandbox.state, keyStore: FileKeyStore(directory: sandbox.keys))
    service.source = FakeSource()
    #expect(await service.connect(phrase: RecoveryPhrase.words(for: entropy).joined(separator: " "), folder: sandbox.root) == .connected)
    await service.syncNow()
    #expect(service.snapshot.profiles.count == 3)

    let vault = TestLoginVault()
    let registry = TestIdentityRegistry()
    let mirror = LoginMirror(vault: vault, registry: registry)
    let open: LoginMirror.Opener = { record in await service.openLogin(record) }
    let first = await mirror.run(service.loginsWanted, open: open)
    #expect(vault.fillable() == [
      "https://shop.example ada Personal": "shop-secret",
      "https://bank.example:8443  Personal": "bank-secret",
      "https://shop.example ada Work": "work-secret",
    ])
    #expect(first.openFailed == 1, "the record sealed for another site never opens")
    #expect(registry.identities.count == 3)
    #expect(!registry.identities.contains { $0.origin.hasPrefix("http:") })

    try mac.delete(p, key("https://shop.example", "ada"))
    try mac.sync([p])
    await service.syncNow()
    await mirror.run(service.loginsWanted, open: open)
    #expect(vault.fillable().keys.sorted() == ["https://bank.example:8443  Personal", "https://shop.example ada Work"])
    #expect(registry.identities.count == 2)

    await service.stopSyncing()
    #expect(service.loginsWanted == .off)
    await mirror.run(service.loginsWanted, open: open)
    #expect(vault.fillable().isEmpty)
    #expect((try vault.items()).isEmpty)
    #expect(registry.identities.isEmpty)
    #expect(try vault.manifest()?.enabled == false)
  }

  @Test func aCachedViewFromBeforeLoginsSyncedIsUnknownNotEmpty() throws {
    let old = #"{"devices":[],"profiles":[{"syncId":"p1","name":"Personal","color":null,"icon":null,"isDefault":true,"theme":null,"deviceTabs":[],"pinned":{"tiles":[],"sections":[]},"bookmarks":[],"history":[]}]}"#
    let snapshot = try JSONDecoder().decode(SyncSnapshot.self, from: Data(old.utf8))
    #expect(snapshot.profiles.first?.logins == nil)
    #expect(SyncService.loginsWanted(in: snapshot) == .unknown)
    #expect(SyncService.loginsWanted(in: .empty) == .unknown)
    var current = snapshot
    current.profiles[0].logins = []
    current.profiles[0].loginsOwner = "p1"
    #expect(SyncService.loginsWanted(in: current) == .on([]))
  }

  @Test func theNativeOriginRuleMatchesTheShippedCompanionBundle() throws {
    let script = try ScriptEngine(scripts: [.sync])
    let encode: (String) -> String = { String(decoding: (try? JSONEncoder().encode($0)) ?? Data(), as: UTF8.self) }
    var candidates = ["https://shop.example", "https://shop.example:8443", "https://shop.example.", "https://192.168.1.10", "https://localhost", "https://Shop.example", "https://127.1", "https://shop.example:443", "http://shop.example", "https://xn--bcher-kva.example", "https://my_host.example", "https://b\u{fc}cher.example", "https://0x7f.0.0.1", "https://2130706433"]
    for hostile in HostileStrings.all {
      candidates += [hostile, "https://\(hostile)", "https://shop.example\(hostile)", "https://\(hostile).example", "https://shop.example:\(hostile)"]
    }
    var disagreements: [String] = []
    for candidate in candidates {
      let bundle = try script.call(.sync, "fillableOrigin", json: [encode(candidate)]) == "true"
      if bundle != LoginOrigin.fillable(candidate) { disagreements.append(candidate.debugDescription) }
    }
    #expect(disagreements == [])
    #expect(candidates.count > 400)
  }
}

enum HostileStrings {
  static let all: [String] = {
    var url = URL(filePath: #filePath)
    while url.path != "/", !FileManager.default.fileExists(atPath: url.appending(path: "scripts/security/hostile-inputs.mjs").path) { url.deleteLastPathComponent() }
    let source = (try? String(contentsOf: url.appending(path: "scripts/security/hostile-inputs.mjs"), encoding: .utf8)) ?? ""
    let context = JSContext()!
    context.evaluateScript(source.replacingOccurrences(of: "export const ", with: "var ").replacingOccurrences(of: "export function ", with: "function "))
    return context.evaluateScript("HOSTILE_STRINGS.map((entry) => entry.value)")?.toArray() as? [String] ?? []
  }()
}
