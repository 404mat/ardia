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
  private var written: [String] = []
  var log: [String] { lock.withLock { written } }

  func manifest() throws -> MirrorManifest? { lock.withLock { storedManifest } }
  func writeManifest(_ manifest: MirrorManifest) throws {
    lock.withLock {
      storedManifest = manifest
      written.append("manifest \(manifest.live.count)")
    }
  }
  func removeManifest() throws {
    lock.withLock {
      storedManifest = nil
      written.append("remove manifest")
    }
  }
  func items() throws -> [VaultItem] { lock.withLock { stored.values.map(\.0) } }
  func item(id: String, version: String) throws -> VaultItem? { lock.withLock { stored["\(id).\(version)"]?.0 } }
  func add(_ item: VaultItem, secret: inout Data) throws {
    let copy = Data(secret)
    VaultSecrets.wipe(&secret)
    lock.withLock {
      stored["\(item.id).\(item.version)"] = (item, copy)
      written.append("add \(item.origin)")
    }
  }
  func delete(id: String, version: String) throws { _ = lock.withLock { stored.removeValue(forKey: "\(id).\(version)") } }
  func deleteAllItems() throws {
    lock.withLock {
      stored = [:]
      written.append("delete all")
    }
  }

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

final class TestFlag: CleanupFlag, @unchecked Sendable {
  private let lock = NSLock()
  private var pending = false
  func isPending() -> Bool { lock.withLock { pending } }
  func setPending(_ value: Bool) { lock.withLock { pending = value } }
}

final class TestIdentityRegistry: IdentityRegistry, @unchecked Sendable {
  private let lock = NSLock()
  private var stored: Set<LoginIdentity> = []
  var identities: Set<LoginIdentity> { lock.withLock { stored } }
  func providerState() async -> Bool? { true }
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

  func seeded(_ sandbox: Sandbox, entropy: Data) throws -> FakeMac {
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
    return mac
  }

  func joined(_ sandbox: Sandbox, entropy: Data) async throws -> SyncService {
    let service = SyncService(directory: sandbox.state, keyStore: FileKeyStore(directory: sandbox.keys))
    service.source = FakeSource()
    #expect(await service.connect(phrase: RecoveryPhrase.words(for: entropy).joined(separator: " "), folder: sandbox.root) == .connected)
    await service.syncNow()
    return service
  }

  func mirror(_ vault: TestLoginVault, registry: TestIdentityRegistry = TestIdentityRegistry()) -> LoginMirror {
    LoginMirror(vault: vault, registry: registry, lock: nil, cleanup: TestFlag())
  }

  func settle(_ driver: LoginsDriver) async {
    for _ in 0..<20 {
      await driver.idle()
      await Task.yield()
    }
  }

  @Test func theDriverFollowsTheMacsLoginsAndStopSyncingLeavesNothing() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    let mac = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    #expect(service.snapshot.profiles.count == 3)
    #expect(service.snapshot.logins?.map(\.owner).sorted() == [Self.personal, Self.work])
    let vault = TestLoginVault()
    let registry = TestIdentityRegistry()
    let driver = LoginsDriver(service: service, mirror: mirror(vault, registry: registry), provider: { .on })
    driver.start()
    await settle(driver)
    #expect(vault.fillable() == [
      "https://shop.example ada Personal": "shop-secret",
      "https://bank.example:8443  Personal": "bank-secret",
      "https://shop.example ada Work": "work-secret",
    ])
    #expect(registry.identities.isEmpty, "no identities in a default build")

    try mac.delete("p:\(Self.personal)", key("https://shop.example", "ada"))
    try mac.sync(["p:\(Self.personal)"])
    await service.syncNow()
    await settle(driver)
    #expect(vault.fillable().keys.sorted() == ["https://bank.example:8443  Personal", "https://shop.example ada Work"])

    try mac.delete("p:\(Self.personal)", key("https://bank.example:8443", ""))
    try mac.delete("p:\(Self.work)", key("https://shop.example", "ada"))
    try mac.delete("p:\(Self.work)", key("https://swapped.example", "ada"))
    try mac.sync(["p:\(Self.personal)", "p:\(Self.work)"])
    await service.syncNow()
    await settle(driver)
    #expect(vault.fillable().isEmpty, "the last login gone is a known-empty view, not an unknown one")

    try mac.put("p:\(Self.personal)", key("https://shop.example", "ada"), seal(mac, "https://shop.example", "ada", "back-again"))
    try mac.sync(["p:\(Self.personal)"])
    await service.syncNow()
    await settle(driver)
    #expect(vault.fillable() == ["https://shop.example ada Personal": "back-again"])

    #expect(await service.stopSyncing())
    await settle(driver)
    #expect(vault.fillable().isEmpty)
    #expect(try vault.items().isEmpty)
    #expect(try vault.manifest() == nil)
    #expect(!service.loginsRevokeFailed)
    #expect(service.loginsConnection.id == nil)
  }

  @Test func finding3_stopSyncingDuringARunRemovesEverythingAtOnceAndTheRunNeverPublishes() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let vault = TestLoginVault()
    let held = Gate()
    let driver = LoginsDriver(service: service, mirror: mirror(vault), provider: { .on }, open: { [weak service] record in
      await held.wait()
      return await service?.openLogin(record) ?? Data("late".utf8)
    })
    driver.start()
    await held.untilWaiting()
    #expect(vault.log == ["manifest 0"])
    let stop = Task { @MainActor in await service.stopSyncing() }
    for _ in 0..<5000 where !vault.log.contains("remove manifest") { await Task.yield() }
    #expect(vault.log == ["manifest 0", "delete all", "remove manifest"], "removed before Stop Syncing does any sync work")
    held.release()
    #expect(await stop.value)
    await settle(driver)
    #expect(vault.fillable().isEmpty)
    #expect(try vault.items().isEmpty)
    #expect(!vault.log.dropFirst(3).contains { $0.hasPrefix("add") || $0.hasPrefix("manifest") }, "\(vault.log)")
  }

  @Test func round3_finding4_connectingAnotherFolderRemovesTheFirstFoldersLoginsBeforeTheSecondsArrive() async throws {
    let first = try Sandbox()
    let second = try Sandbox()
    defer {
      first.remove()
      second.remove()
    }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(first, entropy: entropy)
    let otherEntropy = RecoveryPhrase.generateEntropy()
    let other = try FakeMac(folder: second.folder, entropy: otherEntropy)
    try other.put("app", "dev:\(other.device)", #"{"n":"Mac mini"}"#)
    try other.put("app", "prof:\(Self.personal)", #"{"n":"Home","c":"blue","i":null,"d":true}"#)
    try other.put("p:\(Self.personal)", key("https://second.example", "bo"), seal(other, "https://second.example", "bo", "second-secret"))
    try other.sync(["app", "p:\(Self.personal)"])
    let service = try await joined(first, entropy: entropy)
    let vault = TestLoginVault()
    let driver = LoginsDriver(service: service, mirror: mirror(vault), provider: { .on })
    driver.start()
    await settle(driver)
    #expect(vault.fillable().count == 3)
    let before = service.loginsConnection
    #expect(await service.connect(phrase: RecoveryPhrase.words(for: otherEntropy).joined(separator: " "), folder: second.root) == .connected)
    await service.syncNow()
    await settle(driver)
    #expect(service.loginsConnection.id != before.id && service.loginsConnection.serial >= before.serial + 2)
    let log = vault.log
    let removed = log.lastIndex(of: "delete all") ?? Int.max
    let arrived = log.firstIndex(of: "add https://second.example") ?? -1
    #expect(removed < arrived, "\(log)")
    #expect(vault.fillable() == ["https://second.example bo Home": "second-secret"])
    await service.stopSyncing()
  }

  @Test func finding8_anUnknownProviderKeepsAHealthyMirrorButNeverAStoppedOne() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let vault = TestLoginVault()
    let answer = Answer()
    let driver = LoginsDriver(service: service, mirror: mirror(vault), provider: { answer.value })
    driver.start()
    await settle(driver)
    #expect(vault.fillable().count == 3)
    answer.value = .unknown
    driver.refresh()
    await settle(driver)
    #expect(vault.fillable().count == 3)
    #expect(await service.stopSyncing())
    await settle(driver)
    #expect(try vault.items().isEmpty, "an unknown provider never masks Stop Syncing")
    #expect(driver.lastInputs?.connection.id == nil)
  }

  @Test func round3_aCachedViewFromBeforeLoginsSyncedIsUnreadAndACurrentEmptyOneIsNot() throws {
    let old = #"{"devices":[],"profiles":[{"syncId":"p1","name":"Personal","color":null,"icon":null,"isDefault":true,"theme":null,"deviceTabs":[],"pinned":{"tiles":[],"sections":[]},"bookmarks":[],"history":[],"loginsOwner":"p1"}]}"#
    let snapshot = try JSONDecoder().decode(SyncSnapshot.self, from: Data(old.utf8))
    #expect(snapshot.logins == nil)
    #expect(SyncService.loginsView(in: snapshot) == .unread)
    #expect(SyncService.loginsView(in: .empty) == .unread)
    var current = snapshot
    current.logins = [SyncedLoginOwner(owner: "p1", complete: true, present: [], logins: [])]
    guard case .current(let set) = SyncService.loginsView(in: current) else {
      Issue.record("a current empty view is known")
      return
    }
    #expect(set.records.isEmpty && set.present.keys.sorted() == ["p1"])
    let bare = try JSONDecoder().decode(SyncSnapshot.self, from: Data(#"{"devices":[],"profiles":[],"logins":[]}"#.utf8))
    #expect(SyncService.loginsView(in: bare) == .current(LoginSet(records: [], present: [:])), "no profiles and no logins is a current, empty view")
  }

  @Test func theNativeOriginRuleMatchesTheShippedCompanionBundle() throws {
    let script = try ScriptEngine(scripts: [.sync])
    let encode: (String) -> String = { String(decoding: (try? JSONEncoder().encode($0)) ?? Data(), as: UTF8.self) }
    var candidates = ["https://shop.example", "https://shop.example:8443", "https://shop.example.", "https://192.168.1.10", "https://localhost", "https://Shop.example", "https://127.1", "https://shop.example:443", "http://shop.example", "https://shop.0xg", "https://a.0x1f", "https://a.0x", "https://xn--bcher-kva.example", "https://my_host.example", "https://b\u{fc}cher.example", "https://0x7f.0.0.1", "https://2130706433"]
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

final class Gate: @unchecked Sendable {
  private let lock = NSLock()
  private var released = false
  private var waiting = 0
  private var continuations: [CheckedContinuation<Void, Never>] = []

  func wait() async {
    await withCheckedContinuation { continuation in
      let now = lock.withLock { () -> Bool in
        waiting += 1
        if released { return true }
        continuations.append(continuation)
        return false
      }
      if now { continuation.resume() }
    }
  }

  func untilWaiting() async {
    while lock.withLock({ waiting == 0 }) { await Task.yield() }
  }

  func release() {
    let pending = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
      released = true
      defer { continuations = [] }
      return continuations
    }
    for continuation in pending { continuation.resume() }
  }
}

final class Answer: @unchecked Sendable {
  private let lock = NSLock()
  private var stored: ProviderState = .on
  var value: ProviderState {
    get { lock.withLock { stored } }
    set { lock.withLock { stored = newValue } }
  }
}
