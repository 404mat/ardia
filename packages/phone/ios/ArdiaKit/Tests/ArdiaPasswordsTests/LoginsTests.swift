import CryptoKit
import Foundation
import Testing
@testable import ArdiaPasswords

@Suite struct LoginOriginTests {
  static let fine = ["https://shop.example", "https://shop.example:8443", "https://a.b-c.shop.example", "https://xn--bcher-kva.example", "https://my_host.example", "https://shop.example.", "https://192.168.1.10", "https://192.168.1.10:8443", "https://localhost", "https://shop.0xg", "https://0xcafe.example", "https://a.0x-ray"]

  static let refused = [
    "http://shop.example", "https://shop.example/", "https://shop.example:443", "https://shop.example:0", "https://shop.example:65536", "https://shop.example:08443",
    "https://Shop.example", "https://user@shop.example", "https://user:pass@shop.example", "https://shop.example?next=https://evil.example", "https://shop.example#frag",
    "https://shop.example\\evil.example", "https://shop.example\u{0}.evil.example", "https://shop%2eexample", "https://b\u{fc}cher.example", "https://shop..example",
    "https://-shop.example", "https://shop-.example", "https://.shop.example", "https://[::1]", "https://2130706433", "https://0x7f.0.0.1", "https://a.0x", "https://a.0x1f",
    "https://a.0XFF", "https://127.1", "https://127.0.0.01", "https://256.1.1.1", "https://1.2.3.4.5", "https://shop.example\n", " https://shop.example", "https://", "https://:8443",
    "ftp://shop.example", "javascript:alert(1)", "https://\(String(repeating: "a", count: 64)).example", "https://\(Array(repeating: "a", count: 130).joined(separator: "."))",
  ]

  @Test func takesTheSameOriginsAsTheCompanionView() {
    #expect(Self.fine.filter { !LoginOrigin.fillable($0) } == [])
    #expect(Self.refused.filter { LoginOrigin.fillable($0) } == [])
  }

  @Test func noSharedHostileInputBecomesAnOrigin() {
    var tried = 0
    for hostile in HostileCorpus.strings {
      for candidate in [hostile, "https://\(hostile)", "https://shop.example\(hostile)", "https://\(hostile).example", "https://shop.example:\(hostile)", "\(hostile)https://shop.example"] {
        tried += 1
        if LoginOrigin.fillable(candidate) {
          #expect(candidate.unicodeScalars.allSatisfy { $0.value > 0x20 && $0.value < 0x7F }, "\(candidate.debugDescription)")
          #expect(URLComponents(string: candidate)?.string == candidate)
        }
      }
    }
    #expect(tried > 300)
  }
}

@Suite struct DestinationTests {
  static let saved = "https://shop.example:8443"

  static func origin(_ identifiers: [(String, Bool)]) -> String? {
    RequestedOrigin.of(identifiers.map { RequestIdentifier(identifier: $0.0, isURL: $0.1) })
  }

  @Test func onlyTheExactHttpsOriginWithItsPortIsTheRequest() {
    #expect(Self.origin([("https://shop.example:8443/login?next=1", true)]) == Self.saved)
    #expect(Self.origin([("https://shop.example/login", true)]) == "https://shop.example")
    #expect(Self.origin([("https://shop.example:443/login", true)]) == "https://shop.example")
    #expect(Self.origin([("https://SHOP.example:8443/", true)]) == Self.saved)
    #expect(Self.origin([("https://shop.example.:8443/", true)]) == "https://shop.example.:8443")
  }

  @Test func round3_finding1_aWrittenPortThatIsNotOneTo65535RefusesTheRequest() {
    for page in ["https://shop.example:9223372036854775808/", "https://shop.example:18446744073709551617/login", "https://shop.example:0/", "https://shop.example:65536/", "https://shop.example:00443/", "https://shop.example:08443/", "https://shop.example:/", "https://shop.example:", "https://shop.example:-1/", "https://shop.example:44a/", "https://shop.example:+443/"] {
      #expect(Self.origin([(page, true)]) == nil, "\(page)")
    }
    #expect(Self.origin([("https://shop.example:65535/", true)]) == "https://shop.example:65535")
    #expect(Self.origin([("https://shop.example:1/", true)]) == "https://shop.example:1")
  }

  @Test func http_domainHints_emptyLists_mixedOrigins_andUnicodeGetNoRequestOrigin() {
    #expect(Self.origin([]) == nil)
    #expect(Self.origin([("http://shop.example:8443/login", true)]) == nil)
    #expect(Self.origin([("shop.example", false)]) == nil)
    #expect(Self.origin([("https://shop.example:8443/", true), ("shop.example", false)]) == nil)
    #expect(Self.origin([("https://shop.example:8443/", true), ("https://evil.example/", true)]) == nil)
    #expect(Self.origin([("https://b\u{fc}cher.example/", true)]) == nil)
    #expect(Self.origin([("b\u{fc}cher.example", false)]) == nil)
    #expect(Self.origin([("https://user@shop.example:8443/", true)]) == nil)
    #expect(Self.origin([("https://%73hop.example/", true)]) == nil)
    #expect(Self.origin(Array(repeating: ("https://shop.example:8443/", true), count: RequestedOrigin.mostIdentifiers + 1)) == nil)
  }

}

final class Kit: @unchecked Sendable {
  let events: EventLog
  let store: MemoryStore
  let files: LoginFiles
  let lock: VaultLock
  let registry: FakeRegistry
  let counts = CountLog()
  let publisher: LoginsPublisher

  init(registers: Bool = false, store: MemoryStore? = nil, files: LoginFiles? = nil, registry: FakeRegistry? = nil) {
    let events = store?.events ?? EventLog()
    self.events = events
    self.store = store ?? MemoryStore(events: events)
    self.files = files ?? LoginFiles(directory: FileManager.default.temporaryDirectory.appending(path: "logins-\(UUID().uuidString)", directoryHint: .isDirectory))
    self.registry = registry ?? FakeRegistry(events: events)
    lock = VaultLock(url: self.files.directory.deletingLastPathComponent().appending(path: "\(self.files.directory.lastPathComponent).lock"))
    let counts = counts
    publisher = LoginsPublisher(store: self.store, files: self.files, lock: lock, registry: self.registry, registersIdentities: registers, note: { counts.note($0) })
  }

  static func offered(_ logins: [(String, String, String)], owner: String = "personal", name: String = "Personal") -> OfferedLogins {
    LoginRecords.offered([OwnerLogins(owner: owner, ownerName: name, logins: logins.map { SyncedLoginInput(origin: $0.0, username: $0.1, sealed: TestSealer.seal($0.2, origin: $0.0, username: $0.1)) })])
  }

  static func view(_ logins: [(String, String, String)], owner: String = "personal") -> LoginsView {
    .current(offered(logins, owner: owner))
  }

  @discardableResult
  func pass(_ view: LoginsView, provider: ProviderState = .on, connection: String? = "A", serial: Int = 1, key: @escaping LoginsPublisher.KeySource = { TestSealer.key }) async -> PublishReport {
    await publisher.run(LoginsInputs(provider: provider, connection: LoginsConnection(id: connection, serial: serial), view: view), key: key)
  }

  var shelf: LoginShelf? { LoginsFill.shelf(store: store, files: files) }

  func pick(_ origin: String, _ username: String) -> LoginPick? {
    guard let shelf, let entry = shelf.index.entries.first(where: { $0.origin == origin && $0.username == username }) else { return nil }
    return shelf.pick(entry)
  }

  func fill(_ pick: LoginPick, request: String? = nil, lockWait: Double = 0.2) -> (FillOutcome, String?) {
    var password: String?
    let outcome = LoginsFill.complete(pick, requestOrigin: request ?? pick.origin, context: NSObject(), store: store, files: files, lock: lock, lockWait: lockWait) { _, opened in
      password = opened
      return true
    }
    return (outcome, password)
  }

  func indexFiles() -> [String] {
    ((try? FileManager.default.contentsOfDirectory(atPath: files.directory.path)) ?? []).filter { $0.hasPrefix("index-") }
  }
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
    for _ in 0..<1_000_000 where lock.withLock({ waiting == 0 }) { await Task.yield() }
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

func holdLock(_ lock: VaultLock, for seconds: Double, events: EventLog) async {
  Thread {
    _ = lock.held(within: 5) {
      events.add("extension holds")
      Thread.sleep(forTimeInterval: seconds)
      events.add("extension done")
    }
  }.start()
  for _ in 0..<1_000_000 where events.index("extension holds") == nil { await Task.yield() }
}

@Suite struct OpenerTests {
  @Test func round4_aSealOpensOnlyWithItsOwnKeyOriginAndUsername() throws {
    let sealed = TestSealer.seal("pw", origin: "https://shop.example", username: "ada")
    #expect(try SealedPassword.open(sealed, origin: "https://shop.example", username: "ada", key: TestSealer.key) == "pw")
    #expect(throws: SealedPassword.Failure.authentication) { try SealedPassword.open(sealed, origin: "https://shop.example:8443", username: "ada", key: TestSealer.key) }
    #expect(throws: SealedPassword.Failure.authentication) { try SealedPassword.open(sealed, origin: "https://shop.example", username: "bo", key: TestSealer.key) }
    #expect(throws: SealedPassword.Failure.authentication) { try SealedPassword.open(sealed, origin: "https://shop.example", username: "ada", key: Data(repeating: 1, count: 32)) }
    #expect(throws: SealedPassword.Failure.format) { try SealedPassword.open(sealed, origin: "https://shop.example", username: "ada", key: Data(count: 31)) }
    #expect(throws: SealedPassword.Failure.format) { try SealedPassword.open(String(repeating: "A", count: LoginRecords.longestSealed + 4), origin: "https://shop.example", username: "ada", key: TestSealer.key) }
  }
}

@Suite struct LoginRecordTests {
  @Test func linkedOwnersCountOnceAndTwoProfilesWithTheSameLoginStayTwo() {
    let shop = SyncedLoginInput(origin: "https://shop.example", username: "ada", sealed: "c2VhbGVk")
    let offered = LoginRecords.offered([OwnerLogins(owner: "personal", ownerName: "Personal", logins: [shop]), OwnerLogins(owner: "personal", ownerName: "Personal", logins: [shop]), OwnerLogins(owner: "work", ownerName: "Work", logins: [shop])])
    #expect(offered.entries.count == 2)
    #expect(Set(offered.entries.map(\.profile)) == ["Personal", "Work"])
  }

  @Test func refusesHostileOriginsUsernamesOwnersAndOversizedSeals() {
    var logins: [SyncedLoginInput] = []
    for hostile in HostileCorpus.strings {
      logins.append(SyncedLoginInput(origin: hostile, username: "ada", sealed: "s"))
      logins.append(SyncedLoginInput(origin: "https://\(hostile)", username: "ada", sealed: "s"))
      logins.append(SyncedLoginInput(origin: "https://shop.example", username: "a\(hostile)", sealed: "s"))
    }
    logins.append(SyncedLoginInput(origin: "https://shop.example", username: String(repeating: "u", count: LoginRecords.longestUsername + 1), sealed: "s"))
    logins.append(SyncedLoginInput(origin: "https://shop.example", username: "big", sealed: String(repeating: "s", count: LoginRecords.longestSealed + 1)))
    logins.append(SyncedLoginInput(origin: "https://shop.example", username: "empty", sealed: ""))
    let offered = LoginRecords.offered([OwnerLogins(owner: "personal", ownerName: "Personal\u{202E}\n", logins: logins)])
    #expect(offered.entries.allSatisfy { $0.isWellFormed })
    #expect(offered.entries.allSatisfy { $0.profile == "Personal" })
    #expect(LoginRecords.offered([OwnerLogins(owner: "../etc", ownerName: "X", logins: [SyncedLoginInput(origin: "https://shop.example", username: "ada", sealed: "s")])]).entries.isEmpty)
  }

  @Test func round4_blocker7_theIndexIsBoundedOnceByOneBudgetAndSaysWhenItCut() {
    let many = (0..<(LoginRecords.mostLogins + 3)).map { SyncedLoginInput(origin: "https://site\($0).example", username: "u", sealed: "s\($0)") }
    let offered = LoginRecords.offered([OwnerLogins(owner: "a", ownerName: "A", logins: many)])
    #expect(offered.entries.count == LoginRecords.mostLogins && offered.truncated)
    let heavy = (0..<600).map { SyncedLoginInput(origin: "https://big\($0).example", username: "u", sealed: String(repeating: "s", count: LoginRecords.longestSealed)) }
    let bytes = LoginRecords.offered([OwnerLogins(owner: "a", ownerName: "A", logins: heavy)])
    #expect(bytes.entries.count == LoginRecords.mostSealedBytes / LoginRecords.longestSealed && bytes.truncated)
    let owners = (0...LoginRecords.mostOwners).map { OwnerLogins(owner: "o\($0)", ownerName: "P", logins: [SyncedLoginInput(origin: "https://x\($0).example", username: "u", sealed: "s")]) }
    let cut = LoginRecords.offered(owners)
    #expect(cut.entries.count == LoginRecords.mostOwners && cut.truncated)
    #expect(LoginRecords.offered([], truncated: true).truncated, "the companion's own flag carries through")
    #expect(!LoginRecords.offered([OwnerLogins(owner: "a", ownerName: "A", logins: Array(many.prefix(3)))]).truncated)
  }

  @Test func aLongEmojiProfileNameStaysWithinWhatTheIndexAccepts() {
    let name = String(repeating: "👨‍👩‍👧‍👦", count: 64)
    let offered = LoginRecords.offered([OwnerLogins(owner: "personal", ownerName: name, logins: [SyncedLoginInput(origin: "https://shop.example", username: "ada", sealed: "s")])])
    #expect(offered.entries.count == 1 && offered.entries[0].isWellFormed)
  }
}

@Suite struct LoginsRulesTests {
  static let table = """
    yes  *       *  *           *        revoke
    no   *       -  *           *        revoke
    no   off     A  *           *        revoke
    no   *       A  malformed   *        revoke
    no   *       A  boundB      *        revoke
    no   *       A  unavailable *        hold
    no   unknown A  none        *        hold
    no   unknown A  boundA      *        hold
    no   on      A  none        unread   hold
    no   on      A  boundA      unread   hold
    no   on      A  none        current  activate
    no   on      A  boundA      current  refresh
    """

  @Test func round4_everyInputCombinationDecidesByTheFirstTableRowThatMatches() {
    let rows = Self.table.split(separator: "\n").map { $0.split(separator: " ").map(String.init) }
    var checked = 0
    for pending in ["yes", "no"] {
      for provider in ProviderState.allCases {
        for connection in ["-", "A"] {
          for state in ["none", "boundA", "boundB", "unavailable", "malformed"] {
            for view in ["unread", "current"] {
              let values = [pending, provider.rawValue, connection, state, view]
              let row = rows.first { row in zip(row.prefix(5), values).allSatisfy { $0 == "*" || $0 == $1 } }
              #expect(row != nil, "no row for \(values)")
              let binding: StateBinding = switch state { case "none": .none; case "boundA": .bound("A"); case "boundB": .bound("B"); case "unavailable": .unavailable; default: .malformed }
              let decision = LoginsRules.decide(revokePending: pending == "yes", provider: provider, connection: connection == "-" ? nil : "A", state: binding, view: view == "unread" ? .unread : .current(OfferedLogins(entries: [], truncated: false)))
              #expect(decision.rawValue == row?.last, "\(values)")
              checked += 1
            }
          }
        }
      }
    }
    #expect(checked == 120)
  }
}

@Suite struct PublisherTests {
  static let shop = ("https://shop.example", "ada", "shop-pw")
  static let news = ("https://news.example", "bo", "news-pw")

  @Test func round4_activationAddsTheKeyAndTheStateLastAroundASealedIndex() async throws {
    let kit = Kit()
    let report = await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(report.decision == .activate && report.published == 2)
    let state = try #require(kit.store.state)
    #expect(kit.store.keyTagStored == KeyTag(activation: state.activation, connection: "A"))
    #expect(kit.events.events.suffix(3) == ["delete all", "add key", "add state"])
    #expect(kit.indexFiles() == ["index-\(state.publication)"])
    let raw = try Data(contentsOf: kit.files.directory.appending(path: "index-\(state.publication)"))
    #expect(raw.range(of: Data("shop.example".utf8)) == nil, "the index on disk is sealed")
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    #expect(kit.fill(pick).1 == "shop-pw")
  }

  @Test(arguments: ["deleteAll", "addKey", "writeIndex", "addState"])
  func round4_everyCrashPointOfActivationLeavesFillsDenied(_ step: String) async throws {
    let kit = Kit()
    try FileManager.default.createDirectory(at: kit.files.directory, withIntermediateDirectories: true)
    if step == "writeIndex" {
      try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: kit.files.directory.path)
    } else {
      kit.store.failing = [step]
    }
    let report = await kit.pass(Kit.view([Self.shop]))
    #expect(report.storeFailed == 1, "\(step)")
    #expect(kit.shelf == nil, "\(step)")
    #expect(kit.store.state == nil, "\(step): the state is added last")
    let forged = LoginPick(activation: kit.store.keyTagStored?.activation ?? UUID().uuidString, publication: UUID().uuidString, id: LoginRecords.recordId(owner: "personal", origin: "https://shop.example", username: "ada"), sealDigest: "", origin: "https://shop.example", username: "ada")
    #expect(kit.fill(forged).0 != .filled, "\(step)")
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: kit.files.directory.path)
    kit.store.failing = []
    let next = await kit.pass(Kit.view([Self.shop]))
    #expect(next.decision == .activate && next.published == 1, "\(step)")
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw", "\(step)")
  }

  @Test(arguments: ["writeIndex", "updateState"])
  func round4_everyCrashPointOfRefreshKeepsThePreviousPublication(_ step: String) async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let before = try #require(kit.store.state)
    if step == "writeIndex" {
      try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: kit.files.directory.path)
    } else {
      kit.store.failing = [step]
    }
    let report = await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(report.storeFailed == 1, "\(step)")
    #expect(kit.store.state == before, "\(step)")
    #expect(kit.shelf?.index.entries.map(\.origin) == ["https://shop.example"], "\(step)")
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw", "\(step)")
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: kit.files.directory.path)
    kit.store.failing = []
    await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(kit.shelf?.index.entries.count == 2, "\(step)")
    #expect(kit.indexFiles().count == 1, "\(step): older publications are removed once the state moves")
  }

  @Test func round4_aLoginDeletedOnTheDesktopLeavesTheIndex() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop, Self.news]))
    let pick = try #require(kit.pick("https://news.example", "bo"))
    await kit.pass(Kit.view([Self.shop]))
    #expect(kit.pick("https://news.example", "bo") == nil)
    #expect(kit.fill(pick).0 == .refused(.stale))
  }

  @Test func round4_revokeIsOneDeleteAndLeavesNothingOpenable() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    let deletes = kit.events.count("delete all")
    #expect(await kit.publisher.revoke(serial: 2))
    #expect(kit.events.count("delete all") == deletes + 1)
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil)
    #expect(kit.indexFiles().isEmpty)
    #expect(kit.shelf == nil)
    #expect(kit.fill(pick).0 == .refused(.key))
  }

  @Test func round4_blocker1_revokeTakesTheLockAndWaitsForAFillToFinish() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    await holdLock(kit.lock, for: 0.2, events: kit.events)
    #expect(await kit.publisher.revoke(serial: 2))
    let done = kit.events.index("extension done") ?? Int.max, deleted = kit.events.lastIndex("delete all") ?? -1
    #expect(done < deleted, "\(kit.events.events)")
  }

  @Test func round4_blocker1_aRevokeThatCantTakeTheLockStillDeletesAndSaysSoUntilAPassHoldsIt() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    await holdLock(kit.lock, for: 1.5, events: kit.events)
    #expect(await kit.publisher.revoke(serial: 2))
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil, "deny is the safe direction")
    let waiting = await kit.pass(.unread, connection: nil, serial: 2)
    #expect(waiting.revokeAwaitingLock)
    for _ in 0..<1_000_000 where kit.events.index("extension done") == nil { await Task.yield() }
    let later = await kit.pass(Kit.view([Self.shop]), serial: 3)
    #expect(later.decision == .activate && !later.revokeAwaitingLock)
  }

  @Test func round4_blocker2_aFailedDeleteLeavesADurableDenyUntilARetrySucceeds() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    kit.store.failing = ["deleteAll"]
    #expect(await kit.publisher.revoke(serial: 2) == false)
    #expect(kit.store.state != nil, "the delete failed")
    #expect(kit.files.isOff)
    #expect(kit.shelf == nil)
    #expect(kit.fill(pick).0 == .refused(.off))
    let still = await kit.pass(Kit.view([Self.shop]), serial: 3)
    #expect(still.decision == .revoke && still.leftOnPhone)
    kit.store.failing = []
    let retried = await kit.pass(Kit.view([Self.shop]), serial: 3)
    #expect(retried.decision == .revoke && !retried.leftOnPhone && !kit.files.isOff)
    let back = await kit.pass(Kit.view([Self.shop]), serial: 3)
    #expect(back.decision == .activate)
  }

  @Test func round4_blocker3_aTransientKeychainReadErrorDeletesNothing() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let deletes = kit.events.count("delete all")
    kit.store.transient = true
    for provider in [ProviderState.on, .unknown] {
      let report = await kit.pass(Kit.view([Self.news]), provider: provider)
      #expect(report.decision == .hold)
    }
    #expect(kit.events.count("delete all") == deletes)
    kit.store.transient = false
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw")
  }

  @Test func round4_blocker4_providerOffObservedMidPassFencesThatPass() async throws {
    let kit = Kit()
    let gate = Gate()
    let publisher = kit.publisher
    let running = Task { await kit.pass(Kit.view([Self.shop]), key: { await gate.wait(); return TestSealer.key }) }
    await gate.untilWaiting()
    await publisher.providerTurnedOff()
    gate.release()
    let report = await running.value
    #expect(report.superseded)
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil)
  }

  @Test func round4_aRevokeDuringThePasswordKeyReadLeavesNothingPublished() async throws {
    let kit = Kit()
    let gate = Gate()
    let publisher = kit.publisher
    let running = Task { await kit.pass(Kit.view([Self.shop]), key: { await gate.wait(); return TestSealer.key }) }
    await gate.untilWaiting()
    #expect(await publisher.revoke(serial: 5))
    gate.release()
    let report = await running.value
    #expect(report.superseded)
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil && kit.indexFiles().isEmpty)
    #expect(await kit.pass(Kit.view([Self.shop]), serial: 1).stale)
  }

  @Test func round4_blocker5_identitiesAreClearedOnEveryRevokeAndAtLaunchWithNoState() async throws {
    let kit = Kit(registers: true)
    await kit.pass(Kit.view([Self.shop]))
    #expect(kit.registry.identities.count == 1)
    kit.registry.failsRemoveAll = true
    #expect(await kit.publisher.revoke(serial: 2))
    #expect(kit.registry.identities.count == 1)
    kit.registry.failsRemoveAll = false
    let relaunch = Kit(registers: true, store: kit.store, files: kit.files, registry: kit.registry)
    await relaunch.pass(.unread, connection: "A", serial: 3)
    #expect(kit.registry.identities.isEmpty)
    let store = Kit()
    await store.pass(Kit.view([Self.shop]))
    #expect(store.registry.identities.isEmpty && store.events.count("replace") == 0, "store builds register nothing")
  }

  @Test func round4_blocker6_aPickOnlyFillsTheVersionThatWasSelected() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let first = try #require(kit.pick("https://shop.example", "ada"))
    await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(kit.fill(first).1 == "shop-pw", "the same sealed value in a newer publication still fills")
    await kit.pass(Kit.view([("https://shop.example", "ada", "changed-pw"), Self.news]))
    #expect(kit.fill(first).0 == .refused(.stale), "a changed seal refuses the older pick")
    let changed = try #require(kit.pick("https://shop.example", "ada"))
    #expect(await kit.publisher.revoke(serial: 2))
    await kit.pass(Kit.view([("https://shop.example", "ada", "changed-pw")]), serial: 3)
    #expect(kit.fill(changed).0 == .refused(.stale), "a pick from an earlier activation never fills")
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "changed-pw")
  }

  @Test func round4_aRolledBackOrTamperedIndexIsRefused() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let older = try #require(kit.store.state)
    let olderBytes = try Data(contentsOf: kit.files.directory.appending(path: "index-\(older.publication)"))
    await kit.pass(Kit.view([Self.shop, Self.news]))
    let current = try #require(kit.store.state)
    let url = kit.files.directory.appending(path: "index-\(current.publication)")
    let currentBytes = try Data(contentsOf: url)
    try olderBytes.write(to: url)
    #expect(kit.shelf == nil, "an older index under the current name")
    var flipped = currentBytes
    flipped[flipped.count / 2] ^= 0x01
    try flipped.write(to: url)
    #expect(kit.shelf == nil, "one changed byte")
    try currentBytes.write(to: url)
    #expect(kit.shelf?.index.entries.count == 2)
  }

  @Test func round4_anIndexFromConnectionAWithStateFromBIsRefused() throws {
    let key = SymmetricKey(size: .bits256)
    let activation = UUID().uuidString, publication = UUID().uuidString
    let index = LoginIndex(activation: activation, connection: "A", publication: publication, truncated: false, entries: Kit.offered([Self.shop]).entries)
    let sealed = try #require(index.sealed(with: key))
    let keyData = key.withUnsafeBytes { Data($0) }
    let asB = LoginsState(activation: activation, connection: "B", serial: 1, publication: publication, digest: LoginRecords.digest(sealed), indexKey: keyData)
    #expect(LoginIndex.open(sealed, state: asB) == nil)
    let asA = LoginsState(activation: activation, connection: "A", serial: 1, publication: publication, digest: LoginRecords.digest(sealed), indexKey: keyData)
    #expect(LoginIndex.open(sealed, state: asA) == index)
    var otherActivation = asA
    otherActivation.activation = UUID().uuidString
    #expect(LoginIndex.open(sealed, state: otherActivation) == nil)
  }

  @Test func round4_aNewConnectionRevokesTheOldPublicationBeforeActivatingItsOwn() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]), connection: "A", serial: 1)
    let switched = await kit.pass(.unread, connection: "B", serial: 2)
    #expect(switched.decision == .revoke && kit.store.state == nil && kit.shelf == nil)
    let next = await kit.pass(Kit.view([Self.news]), connection: "B", serial: 2)
    #expect(next.decision == .activate && kit.store.state?.connection == "B")
    #expect(kit.shelf?.index.entries.map(\.origin) == ["https://news.example"])
  }

  @Test func round4_anUnknownProviderOrAnUnreadViewChangesNothing() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let state = kit.store.state
    #expect(await kit.pass(Kit.view([Self.news]), provider: .unknown).decision == .hold)
    #expect(await kit.pass(.unread).decision == .hold)
    #expect(kit.store.state == state)
    #expect(await kit.pass(.unread, provider: .off).decision == .revoke)
    #expect(kit.store.state == nil)
  }

  @Test func aPhoneWithNoPasscodeHoldsNothing() async {
    let kit = Kit()
    kit.store.hasPasscode = false
    let report = await kit.pass(Kit.view([Self.shop]))
    #expect(report.storeFailed == 1)
    #expect(kit.shelf == nil)
  }
}

@Suite struct DestinationFillTests {
  @Test func theHandoffRefusesEveryOtherDestination() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example:8443", "ada", "pw"), ("https://shop.example.", "dot", "pw2")]))
    let pick = try #require(kit.pick("https://shop.example:8443", "ada"))
    func origin(_ page: String) -> String? { RequestedOrigin.of([RequestIdentifier(identifier: page, isURL: true)]) }
    #expect(kit.fill(pick, request: origin("https://shop.example:8443/login")).0 == .filled)
    for page in ["https://shop.example/login", "https://shop.example:9443/login", "https://login.shop.example:8443/", "https://example:8443/", "https://other.example:8443/", "https://shop.example.:8443/", "https://shop.example:9223372036854775808/", "https://shop.example:/", "http://shop.example:8443/"] {
      #expect(kit.fill(pick, request: origin(page) ?? "none").0 == .refused(.origin), "\(page)")
    }
    let dotted = try #require(kit.pick("https://shop.example.", "dot"))
    #expect(kit.fill(dotted, request: "https://shop.example").0 == .refused(.origin), "no trailing-dot folding")
  }

  @Test func thePickerListsOnlyExactMatches() {
    let entries = Kit.offered([("https://shop.example:8443", "ada", "a"), ("https://shop.example", "bo", "b"), ("https://login.shop.example:8443", "cy", "c")]).entries
    #expect(LoginPicker.rows(entries: entries, requestOrigin: "https://shop.example:8443", search: "").map(\.entry.username) == ["ada"])
    #expect(LoginPicker.rows(entries: entries, requestOrigin: "https://shop.example.com:8443", search: "").isEmpty)
    #expect(LoginPicker.rows(entries: entries, requestOrigin: nil, search: "").isEmpty)
  }

  @Test func round4_aFillWaitsForTheLockAndIsRefusedIfItCantTakeIt() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "pw")]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    await holdLock(kit.lock, for: 0.5, events: kit.events)
    #expect(kit.fill(pick, lockWait: 0.05).0 == .refused(.lockBusy))
  }
}

@Suite struct FillGateTests {
  @Test func aCancelledOrFinishedAttemptCanNeverClaimTheHandoff() {
    let gate = FillGate()
    let attempt = gate.begin()!
    gate.cancel()
    #expect(!gate.claim(attempt))
    #expect(gate.begin() == nil)
    let once = FillGate()
    let first = once.begin()!
    #expect(once.claim(first))
    #expect(!once.claim(first))
  }
}

@Suite struct AutoFillCountsTests {
  static func counts() -> (AutoFillCounts, URL) {
    let directory = FileManager.default.temporaryDirectory.appending(path: "autofill-counts-\(UUID().uuidString)")
    return (AutoFillCounts(directory: directory), directory)
  }

  @Test func withSharingOffTheExtensionWritesNothing() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(1)
    counts.setWindow(nil)
    counts.add(.fillsList, window: counts.window())
    #expect(((try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? ["missing"]).isEmpty)
  }

  @Test func aCountKeepsTheWindowReadWhenItsEventHappened() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(5)
    let atEvent = counts.window()
    counts.setWindow(6)
    counts.add(.authCancelled, window: atEvent)
    #expect(counts.take(window: 6) == [:])
    counts.add(.fillsList, window: counts.window())
    #expect(counts.take(window: 6) == [.fillsList: 1])
  }
}

@Suite struct BoundedTests {
  @Test func anIdentityStoreCallThatNeverAnswersGivesUpAtItsDeadline() async {
    let started = ContinuousClock.now
    await #expect(throws: IdentityStoreTimedOut.self) {
      try await Bounded.run(within: 0.05) { () async throws -> Bool in
        try await Task.sleep(for: .seconds(60))
        return true
      }
    }
    #expect(ContinuousClock.now - started < .seconds(5))
    let value = try? await Bounded.run(within: 5) { 7 }
    #expect(value == 7)
  }
}
