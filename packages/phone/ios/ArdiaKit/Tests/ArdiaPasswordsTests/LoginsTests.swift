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
  let counts = CountLog()
  let publisher: LoginsPublisher

  init(store: MemoryStore? = nil, files: LoginFiles? = nil, lockWait: Double = 1, retryEvery: Duration = LoginsPublisher.retryEvery) {
    let events = store?.events ?? EventLog()
    self.events = events
    self.store = store ?? MemoryStore(events: events)
    self.files = files ?? LoginFiles(directory: FileManager.default.temporaryDirectory.appending(path: "logins-\(UUID().uuidString)", directoryHint: .isDirectory))
    lock = VaultLock(url: self.files.directory.deletingLastPathComponent().appending(path: "\(self.files.directory.lastPathComponent).lock"))
    let counts = counts
    publisher = LoginsPublisher(store: self.store, files: self.files, lock: lock, lockWait: lockWait, retryEvery: retryEvery, note: { counts.note($0) })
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

  func indexExists() -> Bool { FileManager.default.fileExists(atPath: files.directory.appending(path: "index").path) }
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

final class HeldLock: @unchecked Sendable {
  fileprivate let letGo = DispatchSemaphore(value: 0)

  func release() {
    letGo.signal()
  }
}

func holdLock(_ lock: VaultLock, events: EventLog, label: String = "extension") async -> HeldLock {
  let held = HeldLock()
  Thread {
    _ = lock.held(within: 60) {
      events.add("\(label) holds")
      held.letGo.wait()
      events.add("\(label) done")
    }
  }.start()
  for _ in 0..<10_000_000 where events.index("\(label) holds") == nil { await Task.yield() }
  return held
}

@Suite struct OpenerTests {
  @Test func aSealOpensOnlyWithItsOwnKeyOriginAndUsername() throws {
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
  static func seal(_ i: Int = 0) -> String { TestSealer.seal("pw\(i)", origin: "https://x.example", username: "u") }

  @Test func linkedOwnersCountOnceAndTwoProfilesWithTheSameLoginStayTwo() {
    let shop = SyncedLoginInput(origin: "https://shop.example", username: "ada", sealed: Self.seal())
    let offered = LoginRecords.offered([OwnerLogins(owner: "personal", ownerName: "Personal", logins: [shop]), OwnerLogins(owner: "personal", ownerName: "Personal", logins: [shop]), OwnerLogins(owner: "work", ownerName: "Work", logins: [shop])])
    #expect(offered.entries.count == 2)
    #expect(Set(offered.entries.map(\.profile)) == ["Personal", "Work"])
  }

  @Test func refusesHostileOriginsUsernamesOwnersAndSeals() {
    var logins: [SyncedLoginInput] = []
    for hostile in HostileCorpus.strings {
      logins.append(SyncedLoginInput(origin: hostile, username: "ada", sealed: Self.seal()))
      logins.append(SyncedLoginInput(origin: "https://\(hostile)", username: "ada", sealed: Self.seal()))
      logins.append(SyncedLoginInput(origin: "https://shop.example", username: "a\(hostile)", sealed: Self.seal()))
      logins.append(SyncedLoginInput(origin: "https://shop.example", username: "s", sealed: hostile))
    }
    logins.append(SyncedLoginInput(origin: "https://shop.example", username: String(repeating: "u", count: LoginRecords.longestUsername + 1), sealed: Self.seal()))
    let offered = LoginRecords.offered([OwnerLogins(owner: "personal", ownerName: "Personal\u{202E}\n", logins: logins)])
    #expect(offered.entries.allSatisfy { $0.isWellFormed })
    #expect(offered.entries.allSatisfy { $0.profile == "Personal" })
    #expect(LoginRecords.offered([OwnerLogins(owner: "../etc", ownerName: "X", logins: [SyncedLoginInput(origin: "https://shop.example", username: "ada", sealed: Self.seal())])]).entries.isEmpty)
  }

  @Test func round5_finding6_onlyBase64SealsAreOfferedAndUTF8BytesFillTheBudget() {
    for bad in [String(repeating: "\"", count: 4000), String(repeating: "\u{1}", count: 4000), "QUJD\n", "QUJD=", "QU JD", "QUJ", "QUJD===", "=QUJ", "QUJD!", "QUJ\u{00E9}", String(repeating: "A", count: LoginRecords.longestSealed + 4)] {
      #expect(!LoginRecords.isSeal(bad), "\(bad.prefix(8).debugDescription)")
    }
    #expect(LoginRecords.isSeal("4pyT") && LoginRecords.isSeal("QQ==") && LoginRecords.isSeal(String(repeating: "A", count: LoginRecords.longestSealed)))
    let name = String(repeating: "ü", count: 90)
    let seal = String(repeating: "A", count: LoginRecords.longestSealed)
    let many = (0..<600).map { SyncedLoginInput(origin: "https://s\(String(format: "%04d", $0)).example", username: name, sealed: seal) }
    let offered = LoginRecords.offered([OwnerLogins(owner: "a", ownerName: name, logins: many)])
    let perRow = LoginRecords.escapedBytes("https://s0000.example") + name.utf8.count + seal.utf8.count
    #expect(offered.entries.count == LoginRecords.mostLoginBytes / perRow && offered.truncated, "\(offered.entries.count)")
    #expect(offered.entries.reduce(0) { $0 + $1.charge } <= LoginRecords.mostLoginBytes)
  }

  @Test func round5_finding6_ownersWithNoLoginsTakeNoSlotAndOneBudgetCuts() {
    var owners = (0..<400).map { OwnerLogins(owner: "e\($0)", ownerName: "P", logins: []) }
    owners.append(OwnerLogins(owner: "last", ownerName: "Last", logins: [SyncedLoginInput(origin: "https://x.example", username: "u", sealed: Self.seal())]))
    let offered = LoginRecords.offered(owners)
    #expect(offered.entries.count == 1 && !offered.truncated)
    let many = (0..<(LoginRecords.mostLogins + 3)).map { SyncedLoginInput(origin: "https://site\($0).example", username: "u", sealed: Self.seal($0)) }
    let cut = LoginRecords.offered([OwnerLogins(owner: "a", ownerName: "A", logins: many)])
    #expect(cut.entries.count == LoginRecords.mostLogins && cut.truncated)
    let crowd = (0...LoginRecords.mostOwners).map { OwnerLogins(owner: "o\($0)", ownerName: "P", logins: [SyncedLoginInput(origin: "https://x\($0).example", username: "u", sealed: Self.seal($0))]) }
    #expect(LoginRecords.offered(crowd).entries.count == LoginRecords.mostOwners && LoginRecords.offered(crowd).truncated)
  }

  @Test func round6_blocker4_theWorstListAtTheLimitsFitsTheIndexFile() throws {
    let username = String(repeating: "\"", count: LoginRecords.longestUsername / 2)
    let profile = String(repeating: "\"", count: LoginRecords.longestProfileNameBytes)
    let owner = String(repeating: "o", count: LoginRecords.longestOwner)
    let origin = { (i: Int) in "https://w\(String(format: "%04d", i)).example" }
    let perLogin = LoginRecords.mostLoginBytes / LoginRecords.mostLogins
    #expect(LoginRecords.usernameFits(username) && !LoginRecords.usernameFits(username + "\""), "a username is bounded by its escaped bytes")
    func written(sealLength: Int) throws -> (count: Int, truncated: Bool) {
      let seal = String(repeating: "/", count: sealLength)
      let logins = (0..<LoginRecords.mostLogins).map { SyncedLoginInput(origin: origin($0), username: username, sealed: seal) }
      let offered = LoginRecords.offered([OwnerLogins(owner: owner, ownerName: profile, logins: logins)])
      #expect(offered.entries.allSatisfy { $0.profile == profile })
      #expect(offered.entries.reduce(0) { $0 + $1.charge } <= LoginRecords.mostLoginBytes)
      let key = SymmetricKey(size: .bits256)
      let activation = UUID().uuidString
      let index = LoginIndex(activation: activation, connection: String(repeating: "/", count: LoginRecords.longestConnection), truncated: offered.truncated, entries: offered.entries)
      let sealed = try #require(index.sealed(with: key), "\(offered.entries.count) rows of seals \(sealLength) long fit the file")
      #expect(sealed.count <= LoginIndex.mostFileBytes)
      let state = LoginsState(activation: activation, connection: index.connection, serial: 1, content: offered.content, digest: LoginRecords.digest(sealed), indexKey: key.withUnsafeBytes { Data($0) })
      #expect(LoginIndex.open(sealed, state: state)?.entries.count == offered.entries.count)
      return (offered.entries.count, offered.truncated)
    }
    let atTheLimits = try written(sealLength: (perLogin - LoginRecords.escapedBytes(origin(0)) - LoginRecords.escapedBytes(username)) / 8 * 4)
    #expect(atTheLimits.count == LoginRecords.mostLogins && !atTheLimits.truncated)
    let sizedByRawBytes = try written(sealLength: (perLogin - origin(0).utf8.count - username.utf8.count) / 4 * 4)
    #expect(sizedByRawBytes.truncated && sizedByRawBytes.count < LoginRecords.mostLogins)
    #expect(LoginIndex.mostFileBytes == LoginRecords.mostLoginBytes + LoginRecords.mostLogins * LoginRecords.rowOverhead + LoginRecords.indexHeaderBytes)
  }

  @Test func round5_theIndexReaderEnforcesTheSameAggregateBound() throws {
    let key = SymmetricKey(size: .bits256)
    let activation = UUID().uuidString
    let entries = (0...LoginRecords.mostLogins).map { i in IndexEntry(id: LoginRecords.recordId(owner: "a", origin: "https://s\(i).example", username: "u"), owner: "a", profile: "P", origin: "https://s\(i).example", username: "u", sealed: Self.seal(i)) }
    let index = LoginIndex(activation: activation, connection: "A", truncated: false, entries: entries)
    let sealed = try #require(index.sealed(with: key))
    let state = LoginsState(activation: activation, connection: "A", serial: 1, content: OfferedLogins(entries: entries, truncated: false).content, digest: LoginRecords.digest(sealed), indexKey: key.withUnsafeBytes { Data($0) })
    #expect(LoginIndex.open(sealed, state: state) == nil, "one record past the bound")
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
    no   unknown A  *           *        hold
    no   on      A  *           unread   hold
    no   on      A  none        current  activate
    no   on      A  boundSame   current  hold
    no   on      A  boundOther  current  replace
    """

  @Test func round5_everyInputCombinationDecidesByTheFirstTableRowThatMatches() {
    let rows = Self.table.split(separator: "\n").map { $0.split(separator: " ").map(String.init) }
    let offered = OfferedLogins(entries: [], truncated: false)
    var checked = 0
    for pending in ["yes", "no"] {
      for provider in ProviderState.allCases {
        for connection in ["-", "A"] {
          for state in ["none", "boundSame", "boundOther", "boundB", "unavailable", "malformed"] {
            for view in ["unread", "current"] {
              let values = [pending, provider.rawValue, connection, state, view]
              let row = rows.first { row in zip(row.prefix(5), values).allSatisfy { $0 == "*" || $0 == $1 } }
              #expect(row != nil, "no row for \(values)")
              let binding: StateBinding = switch state {
              case "none": .none
              case "boundSame": .bound(connection: "A", content: offered.content)
              case "boundOther": .bound(connection: "A", content: String(repeating: "0", count: 64))
              case "boundB": .bound(connection: "B", content: offered.content)
              case "unavailable": .unavailable
              default: .malformed
              }
              let decision = LoginsRules.decide(revokeOwed: pending == "yes", provider: provider, connection: connection == "-" ? nil : "A", state: binding, view: view == "unread" ? .unread : .current(offered))
              #expect(decision.rawValue == row?.last, "\(values)")
              checked += 1
            }
          }
        }
      }
    }
    #expect(checked == 144)
  }
}

@Suite struct PublisherTests {
  static let shop = ("https://shop.example", "ada", "shop-pw")
  static let news = ("https://news.example", "bo", "news-pw")

  @Test func activationAddsTheKeyThenTheIndexThenTheStateLast() async throws {
    let kit = Kit()
    let report = await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(report.decision == .activate && report.published == 2)
    let state = try #require(kit.store.state)
    #expect(kit.store.keyTagStored == KeyTag(activation: state.activation, connection: "A"))
    #expect(kit.events.events.suffix(3).map { $0.split(separator: " ").prefix(2).joined(separator: " ") } == ["delete all", "add key", "add state"])
    let raw = try Data(contentsOf: kit.files.directory.appending(path: "index"))
    #expect(raw.range(of: Data("shop.example".utf8)) == nil)
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw")
  }

  @Test func round5_finding3_anUnchangedViewDoesNothingAndAnyChangeIsANewActivation() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let first = try #require(kit.store.state)
    let deletes = kit.events.count("delete all")
    #expect(await kit.pass(Kit.view([Self.shop])).decision == .hold)
    #expect(kit.events.count("delete all") == deletes && kit.store.state == first)
    let changed = await kit.pass(Kit.view([Self.shop, Self.news]))
    #expect(changed.decision == .replace && changed.revoke == .removed && changed.published == 2)
    #expect(kit.store.state?.activation != first.activation)
  }

  @Test func round5_finding3_deleteAndRecreateOfAnIdenticalLoginRefusesTheOldPick() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let old = try #require(kit.pick("https://shop.example", "ada"))
    await kit.pass(Kit.view([]))
    #expect(kit.fill(old).0 == .refused(.stale))
    await kit.pass(Kit.view([Self.shop]))
    #expect(kit.fill(old).0 == .refused(.stale), "the same login back under a new activation")
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw")
  }

  @Test(arguments: ["addKey", "writeIndex", "addState"])
  func round5_finding3_aViewThatRemovesALoginWhileActivationFailsLeavesNothingFillable(_ step: String) async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop, Self.news]))
    let shop = try #require(kit.pick("https://shop.example", "ada"))
    let news = try #require(kit.pick("https://news.example", "bo"))
    if step == "writeIndex" {
      try FileManager.default.removeItem(at: kit.files.directory.appending(path: "index"))
      try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: kit.files.directory.path)
    } else {
      kit.store.failing = [step]
    }
    let report = await kit.pass(Kit.view([Self.shop]))
    #expect(report.decision == .replace && report.storeFailed == 1, "\(step)")
    #expect(kit.shelf == nil && kit.store.state == nil, "\(step): no passwords until the next successful pass")
    #expect(kit.fill(shop).0 != .filled && kit.fill(news).0 != .filled, "\(step)")
    try FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: kit.files.directory.path)
    kit.store.failing = []
    #expect(await kit.pass(Kit.view([Self.shop])).decision == .activate)
    #expect(kit.shelf?.index.entries.map(\.origin) == ["https://shop.example"], "\(step)")
  }

  @Test func round5_finding1_aFillPausedAfterItsChecksMakesRevokeWait() async throws {
    let kit = Kit(lockWait: 60)
    await kit.pass(Kit.view([Self.shop]))
    let fill = await holdLock(kit.lock, events: kit.events)
    let publisher = kit.publisher
    let revoking = Task { await publisher.revoke(serial: 2) }
    for _ in 0..<1000 { await Task.yield() }
    #expect(kit.store.state != nil, "nothing is deleted while the fill holds the lock")
    fill.release()
    #expect(await revoking.value == .removed)
    let done = kit.events.index("extension done") ?? Int.max, deleted = kit.events.lastIndex("delete all") ?? -1
    #expect(done < deleted, "the revoke waited for the fill: \(kit.events.events)")
  }

  @Test func round6_blocker1_aRevokeThatCantTakeTheLockDeniesAtOnceAndStaysPendingUntilALockedPass() async throws {
    let kit = Kit(lockWait: 0.1, retryEvery: .milliseconds(100))
    await kit.pass(Kit.view([Self.shop]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    let settled = EventLog()
    await kit.publisher.onRevokeSettled { settled.add("settled") }
    let fill = await holdLock(kit.lock, events: kit.events)
    #expect(await kit.publisher.revoke(serial: 2) == .pending, "never removed while a fill holds the lock")
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil, "denied without the lock: a fresh request finds no state")
    #expect(kit.shelf == nil && kit.fill(pick, lockWait: 0.01).0 != .filled)
    #expect(await kit.publisher.leftOnPhone)
    for _ in 0..<5 {
      try await Task.sleep(for: .milliseconds(100))
      #expect(await kit.publisher.leftOnPhone && settled.events.isEmpty, "still owed while the lock is held")
    }
    fill.release()
    for _ in 0..<6000 where settled.count("settled") == 0 {
      try await Task.sleep(for: .milliseconds(5))
    }
    #expect(settled.events == ["settled"], "the retry held the lock once and told the app")
    let cleared = await kit.publisher.leftOnPhone
    #expect(!cleared && !kit.indexExists())

    let failing = Kit(lockWait: 0.1)
    await failing.pass(Kit.view([Self.shop]))
    failing.store.failing = ["deleteAll", "deleteState", "denyState"]
    try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: failing.files.directory.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: failing.files.directory.path) }
    let other = await holdLock(failing.lock, events: failing.events)
    defer { other.release() }
    #expect(await failing.publisher.revoke(serial: 2) == .failed, "an unlocked deny that fails is a failure, not pending")
  }

  @MainActor
  @Test func round6_blocker1_theStatusReadsLeftOnPhoneAfterTheProviderLookupThatRevoked() async throws {
    let kit = Kit(lockWait: 0.05)
    await kit.pass(Kit.view([Self.shop]))
    let fill = await holdLock(kit.lock, events: kit.events)
    defer { fill.release() }
    let publisher = kit.publisher
    let status = await LoginsStatus.sample(publisher) { _ in
      _ = await publisher.providerTurnedOff()
      return .off
    }
    #expect(status == LoginsStatus(provider: .off, leftOnPhone: true, count: 0), "JS never sees leftOnPhone false for a revoke still owed")
  }

  @Test func round6_strandedIndexTempFilesAreRemovedOnActivationAndRevoke() async throws {
    let kit = Kit()
    try FileManager.default.createDirectory(at: kit.files.directory, withIntermediateDirectories: true)
    let stranded = kit.files.directory.appending(path: ".\(UUID().uuidString).tmp")
    try Data("old".utf8).write(to: stranded)
    await kit.pass(Kit.view([Self.shop]))
    #expect(!FileManager.default.fileExists(atPath: stranded.path), "activation clears a temp file a crash left")
    try Data("old".utf8).write(to: stranded)
    #expect(await kit.publisher.revoke(serial: 2) == .removed)
    #expect(!FileManager.default.fileExists(atPath: stranded.path), "and so does revoke")
  }

  @Test func round6_noCountIsWrittenWhileTheRevokeLockIsHeld() async throws {
    let store = MemoryStore()
    let files = LoginFiles(directory: FileManager.default.temporaryDirectory.appending(path: "logins-\(UUID().uuidString)", directoryHint: .isDirectory))
    let lock = VaultLock(url: files.directory.deletingLastPathComponent().appending(path: "\(files.directory.lastPathComponent).lock"))
    let seen = EventLog()
    let publisher = LoginsPublisher(store: store, files: files, lock: lock, lockWait: 0.5, note: { _ in
      seen.add(lock.held(within: 0) { true } == true ? "noted outside the lock" : "noted inside the lock")
    })
    _ = await publisher.run(LoginsInputs(provider: .on, connection: LoginsConnection(id: "A", serial: 1), view: Kit.view([Self.shop])), key: { TestSealer.key })
    store.failing = ["deleteAll", "deleteState", "denyState"]
    try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: files.directory.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: files.directory.path) }
    #expect(await publisher.revoke(serial: 2) == .failed)
    #expect(!seen.events.isEmpty && seen.events.allSatisfy { $0 == "noted outside the lock" }, "\(seen.events)")
  }

  @Test func round5_finding2_aFailedGroupDeleteStillDeniesTheStateOrReportsFailure() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    kit.store.failing = ["deleteAll"]
    #expect(await kit.publisher.revoke(serial: 2) == .denied)
    #expect(kit.store.state == nil && kit.shelf == nil && kit.fill(pick).0 != .filled)

    let denied = Kit()
    await denied.pass(Kit.view([Self.shop]))
    denied.store.failing = ["deleteAll", "deleteState"]
    #expect(await denied.publisher.revoke(serial: 2) == .denied)
    if case .malformed = denied.store.readState() {} else { Issue.record("the state should read as denied") }
    #expect(denied.shelf == nil)

    let failed = Kit()
    await failed.pass(Kit.view([Self.shop]))
    failed.store.failing = ["deleteAll", "deleteState", "denyState"]
    try FileManager.default.setAttributes([.posixPermissions: 0o500], ofItemAtPath: failed.files.directory.path)
    defer { try? FileManager.default.setAttributes([.posixPermissions: 0o700], ofItemAtPath: failed.files.directory.path) }
    #expect(await failed.publisher.revoke(serial: 2) == .failed, "never reported as removed")
    #expect(await failed.publisher.leftOnPhone)
  }

  @Test func round5_finding4_providerOffObservedRevokesEvenIfTheNextLookupTimesOut() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    #expect(await kit.publisher.providerTurnedOff() == .removed)
    let next = await kit.pass(Kit.view([Self.shop]), provider: .unknown, serial: 1)
    #expect(next.decision == .hold && kit.store.state == nil)
  }

  @Test func round5_finding4_aPassCapturesItsEpochBeforeItsFirstSuspension() async throws {
    let kit = Kit()
    let gate = Gate()
    let publisher = kit.publisher
    let running = Task { await kit.pass(Kit.view([Self.shop]), key: { await gate.wait(); return TestSealer.key }) }
    await gate.untilWaiting()
    #expect(await publisher.providerTurnedOff() == .removed)
    gate.release()
    #expect(await running.value.superseded)
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil && !kit.indexExists())
  }

  @Test func round5_aTransientKeychainReadErrorDeletesNothing() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let deletes = kit.events.count("delete all")
    kit.store.transient = true
    for provider in [ProviderState.on, .unknown] {
      #expect(await kit.pass(Kit.view([Self.news]), provider: provider).decision == .hold)
    }
    #expect(kit.events.count("delete all") == deletes)
    kit.store.transient = false
    #expect(kit.fill(try #require(kit.pick("https://shop.example", "ada"))).1 == "shop-pw")
  }

  @Test func revokeIsOneDeleteAndLeavesNothingOpenable() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    let deletes = kit.events.count("delete all")
    #expect(await kit.publisher.revoke(serial: 2) == .removed)
    #expect(kit.events.count("delete all") == deletes + 1)
    #expect(kit.store.state == nil && kit.store.keyTagStored == nil && !kit.indexExists())
    #expect(kit.fill(pick).0 == .refused(.key))
  }

  @Test func aRolledBackOrTamperedIndexIsRefused() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let url = kit.files.directory.appending(path: "index")
    let older = try Data(contentsOf: url)
    await kit.pass(Kit.view([Self.shop, Self.news]))
    let current = try Data(contentsOf: url)
    try older.write(to: url)
    #expect(kit.shelf == nil)
    var flipped = current
    flipped[flipped.count / 2] ^= 0x01
    try flipped.write(to: url)
    #expect(kit.shelf == nil)
    try current.write(to: url)
    #expect(kit.shelf?.index.entries.count == 2)
  }

  @Test func round5_theIndexAndConsentReadsRefuseNonRegularAndOversizedFiles() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]))
    let url = kit.files.directory.appending(path: "index")
    let real = kit.files.directory.appending(path: "real")
    try FileManager.default.moveItem(at: url, to: real)
    try FileManager.default.createSymbolicLink(at: url, withDestinationURL: real)
    #expect(kit.files.readIndex() == nil && kit.shelf == nil)
    try FileManager.default.removeItem(at: url)
    try FileManager.default.createDirectory(at: url, withIntermediateDirectories: false)
    #expect(kit.files.readIndex() == nil)
    try FileManager.default.removeItem(at: url)
    try Data(count: LoginIndex.mostFileBytes + 1).write(to: url)
    #expect(kit.files.readIndex() == nil)
    try FileManager.default.removeItem(at: url)
    #expect(mkfifo(url.path, 0o600) == 0)
    #expect(kit.files.readIndex() == nil, "a pipe is refused without blocking")
    let countsDirectory = FileManager.default.temporaryDirectory.appending(path: "counts-\(UUID().uuidString)")
    let counts = AutoFillCounts(directory: countsDirectory)
    counts.setWindow(3)
    #expect(counts.window() == 3)
    let window = countsDirectory.appending(path: "consent-window")
    try FileManager.default.removeItem(at: window)
    try FileManager.default.createSymbolicLink(at: window, withDestinationURL: real)
    #expect(counts.window() == nil)
  }

  @Test func anIndexFromConnectionAWithStateFromBIsRefused() throws {
    let key = SymmetricKey(size: .bits256)
    let activation = UUID().uuidString
    let offered = Kit.offered([Self.shop])
    let index = LoginIndex(activation: activation, connection: "A", truncated: false, entries: offered.entries)
    let sealed = try #require(index.sealed(with: key))
    let keyData = key.withUnsafeBytes { Data($0) }
    #expect(LoginIndex.open(sealed, state: LoginsState(activation: activation, connection: "B", serial: 1, content: offered.content, digest: LoginRecords.digest(sealed), indexKey: keyData)) == nil)
    #expect(LoginIndex.open(sealed, state: LoginsState(activation: activation, connection: "A", serial: 1, content: offered.content, digest: LoginRecords.digest(sealed), indexKey: keyData)) == index)
    #expect(LoginIndex.open(sealed, state: LoginsState(activation: UUID().uuidString, connection: "A", serial: 1, content: offered.content, digest: LoginRecords.digest(sealed), indexKey: keyData)) == nil)
  }

  @Test func aNewConnectionRevokesTheOldActivationBeforeItsOwn() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([Self.shop]), connection: "A", serial: 1)
    let switched = await kit.pass(.unread, connection: "B", serial: 2)
    #expect(switched.decision == .revoke && kit.store.state == nil)
    #expect(await kit.pass(Kit.view([Self.news]), connection: "B", serial: 2).decision == .activate)
    #expect(kit.shelf?.index.entries.map(\.origin) == ["https://news.example"])
  }

  @Test func aPhoneWithNoPasscodeHoldsNothing() async {
    let kit = Kit()
    kit.store.hasPasscode = false
    let report = await kit.pass(Kit.view([Self.shop]))
    #expect(report.storeFailed == 1 && kit.shelf == nil)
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
    #expect(kit.fill(try #require(kit.pick("https://shop.example.", "dot")), request: "https://shop.example").0 == .refused(.origin))
  }

  @Test func thePickerListsOnlyExactMatchesAndCarriesNoSeals() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example:8443", "ada", "a"), ("https://shop.example", "bo", "b"), ("https://login.shop.example:8443", "cy", "c")]))
    #expect(LoginPicker.rows(shelf: kit.shelf, requestOrigin: "https://shop.example:8443").map(\.username) == ["ada"])
    #expect(LoginPicker.rows(shelf: kit.shelf, requestOrigin: "https://shop.example.com:8443").isEmpty)
    #expect(LoginPicker.rows(shelf: kit.shelf, requestOrigin: nil).isEmpty)
    #expect(LoginPicker.rows(shelf: nil, requestOrigin: "https://shop.example:8443").isEmpty)
  }

  @Test func aFillWaitsForTheLockAndIsRefusedIfItCantTakeIt() async throws {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "pw")]))
    let pick = try #require(kit.pick("https://shop.example", "ada"))
    let other = await holdLock(kit.lock, events: kit.events)
    defer { other.release() }
    #expect(kit.fill(pick, lockWait: 0.05).0 == .refused(.lockBusy))
  }
}

@Suite struct ProviderLookupTests {
  @Test func round5_aLookupThatNeverAnswersIsUnknown() async {
    let started = ContinuousClock.now
    #expect(await ProviderLookup { try? await Task.sleep(for: .seconds(60)); return true }.state(epoch: 0, within: 0.05) == .unknown)
    #expect(ContinuousClock.now - started < .seconds(5))
    #expect(await ProviderLookup { true }.state(epoch: 0, within: 5) == .on)
    #expect(await ProviderLookup { false }.state(epoch: 0, within: 5) == .off)
  }

  @Test func round7_blocker3_anAnswerFromALookupThatBeganInAnOlderEpochIsNeverUsed() async {
    let reads = EventLog()
    let slowOn = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      if reads.count("read") == 1 {
        await slowOn.wait()
        return true
      }
      return false
    }
    let before = Task { await lookup.state(epoch: 0, within: 5) }
    for _ in 0..<100_000 where reads.count("read") == 0 { await Task.yield() }
    let after = Task { await lookup.state(epoch: 1, within: 5) }
    for _ in 0..<100_000 where await lookup.waiters < 2 { await Task.yield() }
    slowOn.release()
    #expect(await before.value == .on, "the caller of the old epoch gets its own answer")
    #expect(await after.value == .off, "a caller of the new epoch waits for the old read to end and reads again")
    #expect(reads.count("read") == 2)
  }

  @Test func round7_blocker3_aNativeCallThatNeverAnswersDoesNotBlockLaterCallers() async {
    let reads = EventLog()
    let never = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      if reads.count("read") == 1 { await never.wait() }
      return true
    }
    #expect(await lookup.state(epoch: 0, within: 0.05) == .unknown)
    #expect(await lookup.state(epoch: 0, within: 5) == .on, "a later caller starts a fresh read")
    #expect(reads.count("read") == 2)
    #expect(await lookup.waiters == 0)
    never.release()
  }

  @Test func round7_atMostOneAbandonedReadStaysOutstanding() async {
    let reads = EventLog()
    let answer = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      await answer.wait()
      return true
    }
    for _ in 0..<20 {
      #expect(await lookup.state(epoch: 0, within: 0.01) == .unknown)
    }
    #expect(reads.count("read") == 2, "one abandoned read and one running read, however many callers time out")
    #expect(await lookup.nativeReadsInFlight == 2)
    #expect(await lookup.waiters == 0, "a caller that timed out leaves nothing waiting")
    async let shared = lookup.state(epoch: 0, within: 5)
    for _ in 0..<1000 where await lookup.waiters == 0 { await Task.yield() }
    answer.release()
    #expect(await shared == .on && reads.count("read") == 2)
    for _ in 0..<1000 where await lookup.nativeReadsInFlight > 0 { await Task.yield() }
    #expect(await lookup.state(epoch: 0, within: 5) == .on && reads.count("read") == 3, "a finished read starts fresh")
  }

  @Test func round5_finding7_noIdentityRegistrySymbolsRemain() throws {
    let roots = ["packages/phone/ios", "apps/phone/ios/AutoFill"].map { RepoFiles.root.appending(path: $0) }
    var found: [String] = []
    for root in roots {
      let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil)
      while let url = walker?.nextObject() as? URL {
        guard url.pathExtension == "swift", !url.path.contains("/Tests/"), let text = try? String(contentsOf: url, encoding: .utf8) else { continue }
        for symbol in ["IdentityRegistry", "replaceCredentialIdentities", "removeAllCredentialIdentities", "removeCredentialIdentities", "ArdiaLoginsRegisterIdentities", "ASPasswordCredentialIdentity("] where text.contains(symbol) {
          found.append("\(url.lastPathComponent): \(symbol)")
        }
      }
    }
    #expect(found == [])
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

