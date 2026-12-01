import ArdiaPasswords
import ArdiaShared
import ArdiaSyncCore
import Foundation
import JavaScriptCore
import Testing
@testable import ArdiaSync

final class SyncTestStore: LoginStore, @unchecked Sendable {
  private let lock = NSLock()
  private var storedState: LoginsState?
  private var storedKey: (Data, KeyTag)?
  private var written: [String] = []
  var log: [String] { lock.withLock { written } }
  var state: LoginsState? { lock.withLock { storedState } }
  var hasKey: Bool { lock.withLock { storedKey != nil } }

  func readState() -> StoreRead<LoginsState> { lock.withLock { storedState.map { .value($0) } ?? .missing } }
  func addState(_ state: LoginsState) throws {
    lock.withLock {
      storedState = state
      written.append("add state \(state.connection) \(state.content.prefix(8))")
    }
  }
  func deleteState() throws {
    lock.withLock {
      storedState = nil
      written.append("delete state")
    }
  }
  func denyState() throws {
    lock.withLock { written.append("deny state") }
  }
  func addKey(_ key: inout Data, tag: KeyTag) throws {
    let copy = Data(key)
    VaultSecrets.wipe(&key)
    lock.withLock {
      storedKey = (copy, tag)
      written.append("add key")
    }
  }
  func keyTag() -> StoreRead<KeyTag> { lock.withLock { storedKey.map { .value($0.1) } ?? .missing } }
  func readKey(authenticatedWith context: AnyObject) -> KeyRead { lock.withLock { storedKey.map { .key(Data($0.0), $0.1) } ?? .missing } }
  func deleteAll() throws {
    lock.withLock {
      storedState = nil
      storedKey = nil
      written.append("delete all")
    }
  }
}

struct LoginsKit {
  let store = SyncTestStore()
  let files = LoginFiles(directory: FileManager.default.temporaryDirectory.appending(path: "sync-logins-\(UUID().uuidString)", directoryHint: .isDirectory))
  var lock: VaultLock { VaultLock(url: files.directory.deletingLastPathComponent().appending(path: "\(files.directory.lastPathComponent).lock")) }
  var publisher: LoginsPublisher { LoginsPublisher(store: store, files: files, lock: lock) }

  var shelf: LoginShelf? { LoginsFill.shelf(store: store, files: files) }

  func filled() -> [String: String] {
    guard let shelf else { return [:] }
    var out: [String: String] = [:]
    for entry in shelf.index.entries {
      var opened = "refused"
      let outcome = LoginsFill.complete(shelf.pick(entry), requestOrigin: entry.origin, context: NSObject(), store: store, files: files, lock: lock) { _, password in
        opened = password
        return true
      }
      out["\(entry.origin) \(entry.username) \(entry.profile)"] = outcome == .filled ? opened : "\(outcome)"
    }
    return out
  }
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


  static var repoRoot: URL {
    var url = URL(filePath: #filePath)
    while url.path != "/", !FileManager.default.fileExists(atPath: url.appending(path: "scripts/security/hostile-inputs.mjs").path) { url.deleteLastPathComponent() }
    return url
  }

  struct ReadCases: Decodable {
    struct Case: Decodable {
      var name: String
      var origin: String
      var username: String
      var sealed: String
      var outcomes: [String: [String: String]?]
    }

    var entropy: String
    var cases: [Case]
  }

  @Test func round4_theOpenerAndTheAppsKeyReadTheSharedPasswordVectorsAsTheSwiftReferenceDid() throws {
    let table = try JSONDecoder().decode(ReadCases.self, from: Data(contentsOf: Self.repoRoot.appending(path: "packages/core-rs/tests/password-read-cases.json")))
    let inputs = try JSONSerialization.jsonObject(with: Data(contentsOf: Self.repoRoot.appending(path: "packages/sync/tests/fixtures/sync-vectors/inputs.json"))) as? [String: Any] ?? [:]
    let hex = try #require((inputs["entropies"] as? [String: String])?[table.entropy])
    let entropy = Data(stride(from: 0, to: hex.count, by: 2).map { UInt8(hex[hex.index(hex.startIndex, offsetBy: $0)...].prefix(2), radix: 16)! })
    let key = try #require(PasswordKey.derive(entropy: entropy))
    #expect(table.cases.count >= 14)
    let scalars: ([String: String]) -> [String: [UInt32]] = { $0.mapValues { $0.unicodeScalars.map(\.value) } }
    for item in table.cases {
      let expected = try #require(item.outcomes["swift"] ?? nil, "\(item.name)")
      let got: [String: String]
      do {
        got = ["password": try SealedPassword.open(item.sealed, origin: item.origin, username: item.username, key: key)]
      } catch SealedPassword.Failure.authentication {
        got = ["error": "authentication"]
      } catch {
        got = ["error": "format"]
      }
      if expected["password"] == "" {
        #expect(got == ["error": "format"], "\(item.name): the phone never fills an empty password")
      } else {
        #expect(scalars(got) == scalars(expected), "\(item.name)")
      }
    }
  }

  func settle(_ driver: LoginsDriver) async {
    for _ in 0..<20 {
      await driver.idle()
      await Task.yield()
    }
  }

  @Test func round4_theDriverPublishesTheMacsLoginsAndAFillOpensTheCoresOwnSeal() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    let mac = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let kit = LoginsKit()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { .on })
    driver.start()
    await settle(driver)
    #expect(kit.filled() == [
      "https://shop.example ada Personal": "shop-secret",
      "https://bank.example:8443  Personal": "bank-secret",
      "https://shop.example ada Work": "work-secret",
      "https://swapped.example ada Work": "refused(ArdiaPasswords.FillRefusal.open)",
    ])

    try mac.delete("p:\(Self.personal)", key("https://shop.example", "ada"))
    try mac.sync(["p:\(Self.personal)"])
    await service.syncNow()
    await settle(driver)
    #expect(kit.filled().keys.sorted() == ["https://bank.example:8443  Personal", "https://shop.example ada Work", "https://swapped.example ada Work"])

    #expect(await service.stopSyncing())
    await settle(driver)
    #expect(kit.store.state == nil && !kit.store.hasKey && kit.shelf == nil)
    #expect(service.loginsConnection.id == nil && !service.loginsRevokeFailed)
  }

  @Test func round4_stopSyncingDuringAnActivationDeletesAtOnceAndThatActivationNeverLands() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let kit = LoginsKit()
    let held = Gate()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { .on }, key: { [weak service] in
      await held.wait()
      return await service?.loginsPasswordKey()
    })
    driver.start()
    await held.untilWaiting()
    let stop = Task { @MainActor in await service.stopSyncing() }
    for _ in 0..<5000 where !kit.store.log.contains("delete all") { await Task.yield() }
    #expect(kit.store.log == ["delete all"], "deleted before Stop Syncing does any sync work")
    held.release()
    #expect(await stop.value)
    await settle(driver)
    #expect(kit.store.state == nil && !kit.store.hasKey && kit.shelf == nil)
    #expect(!kit.store.log.contains { $0.hasPrefix("add") }, "\(kit.store.log)")
  }

  @Test func round5_finding2_anExtensionOnlyLaunchAfterAnInterruptedStopDeniesAndARelaunchFinishesTheTeardown() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let kit = LoginsKit()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { .on })
    driver.start()
    await settle(driver)
    #expect(kit.shelf != nil)
    let held = Gate()
    service.afterLoginsRevoked = { await held.wait() }
    let stop = Task { @MainActor in await service.stopSyncing() }
    await held.untilWaiting()
    #expect(kit.shelf == nil && kit.store.state == nil && !kit.store.hasKey, "an extension launched now finds nothing to fill")
    #expect(kit.store.log.suffix(1) == ["delete all"])
    let relaunched = SyncService(directory: sandbox.state, keyStore: FileKeyStore(directory: sandbox.keys))
    relaunched.start()
    #expect(!relaunched.isEnabled && relaunched.loginsConnection.id == nil, "a relaunch never adopts the old connection")
    #expect(relaunched.hasPendingRetirement, "and finishes retiring this device")
    held.release()
    #expect(await stop.value)
  }

  @Test func round5_finding5_changeFolderRevokesAndPublishesOnlyAfterReadingTheNewFolder() async throws {
    let first = try Sandbox()
    let second = try Sandbox()
    defer {
      first.remove()
      second.remove()
    }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(first, entropy: entropy)
    let service = try await joined(first, entropy: entropy)
    let kit = LoginsKit()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { .on })
    driver.start()
    await settle(driver)
    let before = try #require(kit.store.state)
    #expect(kit.filled().count == 4)
    try FileManager.default.removeItem(at: second.folder)
    try FileManager.default.copyItem(at: first.folder, to: second.folder)
    let mark = kit.store.log.count
    #expect(await service.changeFolder(second.root) == .connected)
    #expect(!service.loginsViewIsCurrent, "the view from the old folder never counts")
    #expect(kit.store.state == nil && kit.shelf == nil, "the old activation is gone before the new folder is read")
    await service.syncNow()
    await settle(driver)
    let after = Array(kit.store.log.dropFirst(mark))
    let removed = after.firstIndex(of: "delete all") ?? Int.max
    let added = after.firstIndex { $0.hasPrefix("add state") } ?? -1
    #expect(removed < added, "\(after)")
    #expect(service.loginsViewIsCurrent && kit.filled().count == 4)
    #expect(kit.store.state?.activation != before.activation)
    await service.stopSyncing()
  }

  @Test func round5_finding5_aRelaunchAfterChangeFolderStillWaitsForTheNewFolder() async throws {
    let first = try Sandbox()
    let second = try Sandbox()
    defer {
      first.remove()
      second.remove()
    }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(first, entropy: entropy)
    let service = try await joined(first, entropy: entropy)
    try FileManager.default.removeItem(at: second.folder)
    try FileManager.default.copyItem(at: first.folder, to: second.folder)
    #expect(await service.changeFolder(second.root) == .connected)
    await service.close()
    for name in try FileManager.default.contentsOfDirectory(atPath: second.folder.path) { try FileManager.default.removeItem(at: second.folder.appending(path: name)) }
    let relaunched = SyncService(directory: first.state, keyStore: FileKeyStore(directory: first.keys))
    relaunched.source = FakeSource()
    relaunched.start()
    for _ in 0..<200 where !relaunched.hasReadCache {
      await relaunched.syncNow()
      await Task.yield()
    }
    #expect(relaunched.isEnabled && relaunched.loginsConnection.id != nil && relaunched.hasReadCache, "\(relaunched.phase)")
    #expect(!relaunched.loginsViewIsCurrent, "the cached view from before Change Folder never counts, even after a relaunch")
    #expect(relaunched.loginsView == .unread)
    await relaunched.close()
  }

  @Test func round4_connectingAnotherFolderRemovesTheFirstFoldersLoginsBeforeTheSecondsArrive() async throws {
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
    let kit = LoginsKit()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { .on })
    driver.start()
    await settle(driver)
    let firstConnection = try #require(kit.store.state?.connection)
    #expect(kit.filled().count == 4)
    #expect(await service.connect(phrase: RecoveryPhrase.words(for: otherEntropy).joined(separator: " "), folder: second.root) == .connected)
    await service.syncNow()
    await settle(driver)
    let log = kit.store.log
    let removed = log.lastIndex(of: "delete all") ?? Int.max
    let arrived = log.lastIndex { $0.hasPrefix("add state") && !$0.contains(firstConnection) } ?? -1
    #expect(removed < arrived, "\(log)")
    #expect(kit.filled() == ["https://second.example bo Home": "second-secret"])
    await service.stopSyncing()
  }

  @Test func round4_anUnknownProviderKeepsThePublicationButNeverAStoppedOne() async throws {
    let sandbox = try Sandbox()
    defer { sandbox.remove() }
    let entropy = RecoveryPhrase.generateEntropy()
    _ = try seeded(sandbox, entropy: entropy)
    let service = try await joined(sandbox, entropy: entropy)
    let kit = LoginsKit()
    let answer = Answer()
    let driver = LoginsDriver(service: service, publisher: kit.publisher, provider: { answer.value })
    driver.start()
    await settle(driver)
    #expect(kit.filled().count == 4)
    answer.value = .unknown
    driver.refresh()
    await settle(driver)
    #expect(kit.filled().count == 4)
    #expect(await service.stopSyncing())
    await settle(driver)
    #expect(kit.shelf == nil && kit.store.state == nil, "an unknown provider never masks Stop Syncing")
  }

  @Test func round4_aCachedViewFromBeforeLoginsSyncedIsUnreadAndACurrentEmptyOneIsNot() throws {
    let old = #"{"devices":[],"profiles":[{"syncId":"p1","name":"Personal","color":null,"icon":null,"isDefault":true,"theme":null,"deviceTabs":[],"pinned":{"tiles":[],"sections":[]},"bookmarks":[],"history":[],"loginsOwner":"p1"}]}"#
    let snapshot = try JSONDecoder().decode(SyncSnapshot.self, from: Data(old.utf8))
    #expect(SyncService.loginsView(in: snapshot) == .unread)
    #expect(SyncService.loginsView(in: .empty) == .unread)
    let bare = try JSONDecoder().decode(SyncSnapshot.self, from: Data(#"{"devices":[],"profiles":[],"logins":[],"loginsTruncated":false}"#.utf8))
    #expect(SyncService.loginsView(in: bare) == .current(OfferedLogins(entries: [], truncated: false)))
    let older = try JSONDecoder().decode(SyncSnapshot.self, from: Data(#"{"devices":[],"profiles":[],"logins":[{"owner":"p1","complete":true,"present":[],"logins":[]}]}"#.utf8))
    #expect(SyncService.loginsView(in: older) == .current(OfferedLogins(entries: [], truncated: false)), "a round-3 cache still reads")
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
