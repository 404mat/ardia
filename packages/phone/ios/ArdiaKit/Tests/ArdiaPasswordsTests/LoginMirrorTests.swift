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

  @Test func theHandoffRefusesEveryOtherDestination() async {
    let kit = Kit()
    await kit.pass(Kit.view([(Self.saved, "ada", "s1"), ("https://shop.example.", "dot", "s2")]))
    let items = try! kit.vault.items()
    let manifest = try! kit.vault.manifest()
    let item = items.first { $0.origin == Self.saved }!
    let dotted = items.first { $0.origin == "https://shop.example." }!
    let secret = kit.vault.secret(item)!
    func hands(_ request: String?) -> Bool { CredentialCheck.handOver(requestOrigin: request, recordId: item.id, item: item, secret: secret, manifest: manifest) }
    #expect(hands(Self.origin([("https://shop.example:8443/login", true)])))
    for page in ["https://shop.example/login", "https://shop.example:9443/login", "https://login.shop.example:8443/", "https://example:8443/", "https://other.example:8443/", "https://shop.example.:8443/", "https://shop.example:9223372036854775808/", "https://shop.example:/"] {
      #expect(!hands(Self.origin([(page, true)])), "\(page)")
    }
    #expect(!hands(Self.origin([("http://shop.example:8443/", true)])))
    #expect(!hands(Self.origin([("shop.example", false)])))
    #expect(!hands(nil))
    #expect(!CredentialCheck.handOver(requestOrigin: Self.origin([("https://shop.example:9223372036854775808/", true)]) ?? "https://shop.example", recordId: dotted.id, item: dotted, secret: kit.vault.secret(dotted)!, manifest: manifest), "no trailing-dot folding")
  }

  @Test func thePickerListsOnlyExactMatchesAndOtherwiseNothing() async {
    let kit = Kit()
    await kit.pass(Kit.view([(Self.saved, "ada", "s1"), ("https://shop.example", "bo", "s2"), ("https://login.shop.example:8443", "cy", "s3")]))
    let manifest = try! kit.vault.manifest()
    let lookup: (String, MirrorManifest) -> VaultItem? = { id, manifest in kit.vault.liveItem(id: id, in: manifest) }
    #expect(LoginPicker.rows(manifest: manifest, requestOrigin: Self.saved, search: "", lookup: lookup).map(\.item.username) == ["ada"])
    #expect(LoginPicker.rows(manifest: manifest, requestOrigin: Self.origin([("https://shop.example.com:8443/", true)]), search: "", lookup: lookup).isEmpty)
    #expect(LoginPicker.rows(manifest: manifest, requestOrigin: nil, search: "", lookup: lookup).isEmpty)
    #expect(LoginPicker.rows(manifest: nil, requestOrigin: Self.saved, search: "", lookup: lookup).isEmpty)
  }

  @Test func round3_finding11_thePickerReadsLiveRowsByTheirExactAccountsSoStaleVersionsCannotHideThem() async {
    let kit = Kit()
    await kit.pass(Kit.view([(Self.saved, "ada", "s1")]))
    let live = try! kit.vault.items()[0]
    for _ in 0..<(LoginPicker.mostRows + 20) {
      var stale = Data("{\"g\":1,\"v\":\"x\",\"p\":\"old\"}".utf8)
      var copy = live
      copy.version = UUID().uuidString
      try! kit.vault.add(copy, secret: &stale)
    }
    let manifest = try! kit.vault.manifest()
    var reads = 0
    let rows = LoginPicker.rows(manifest: manifest, requestOrigin: Self.saved, search: "") { id, manifest in
      reads += 1
      return kit.vault.liveItem(id: id, in: manifest)
    }
    #expect(rows.map(\.item.version) == [live.version])
    #expect(reads == 1)
    await kit.pass(Kit.view([(Self.saved, "ada", "s2")]))
    #expect(try! kit.vault.items().count == 1, "publishing a new version deletes every stale one")
  }
}

final class Kit: @unchecked Sendable {
  let events: EventLog
  let vault: MemoryVault
  let registry: FakeRegistry
  let counts = CountLog()
  let cleanup: MemoryFlag
  let lock: VaultLock
  let mirror: LoginMirror

  init(registers: Bool = false, mostRecords: Int = LoginRecords.mostRecords, cleanup: MemoryFlag = MemoryFlag(), vault: MemoryVault? = nil, registry: FakeRegistry? = nil, events: EventLog? = nil) {
    let events = events ?? vault?.events ?? EventLog()
    self.events = events
    self.vault = vault ?? MemoryVault(events: events)
    self.registry = registry ?? FakeRegistry(events: events)
    self.cleanup = cleanup
    lock = VaultLock(url: FileManager.default.temporaryDirectory.appending(path: "logins-\(UUID().uuidString).lock"))
    let counts = counts
    mirror = LoginMirror(vault: self.vault, registry: self.registry, lock: lock, cleanup: cleanup, registersIdentities: registers, mostRecords: mostRecords, note: { counts.note($0) })
  }

  static func set(_ logins: [(String, String, String)], owner: String = "personal", name: String = "Personal", extra: [(String, String)] = [], complete: Bool = true) -> LoginSet {
    LoginRecords.collect(owners: [LoginRecordTests.owner(owner, name, logins, complete: complete, extra: extra)])
  }

  static func view(_ logins: [(String, String, String)], owner: String = "personal", extra: [(String, String)] = [], complete: Bool = true) -> LoginsView {
    .current(set(logins, owner: owner, extra: extra, complete: complete))
  }

  static let opener: LoginMirror.Opener = { record in
    record.sealed.hasPrefix("bad") ? nil : Data("pw-\(record.sealed)".utf8)
  }

  @discardableResult
  func pass(_ view: LoginsView, provider: ProviderState = .on, connection: String? = "A", serial: Int = 1, open: LoginMirror.Opener = Kit.opener) async -> MirrorReport {
    await mirror.run(LoginsInputs(provider: provider, connection: LoginsConnection(id: connection, serial: serial), view: view), open: open)
  }

  func since(_ prefix: String) -> [String] {
    let all = events.events
    guard let start = all.lastIndex(where: { $0.hasPrefix(prefix) }) else { return all }
    return Array(all[(start + 1)...])
  }
}

@Suite struct LoginsRulesTests {
  static let table = """
    on    -  empty   unread   revoke
    on    -  empty   current  revoke
    on    -  boundA  unread   revoke
    on    -  boundA  current  revoke
    on    -  boundB  unread   revoke
    on    -  boundB  current  revoke
    on    -  unbound unread   revoke
    on    -  unbound current  revoke
    off   -  empty   unread   revoke
    off   -  empty   current  revoke
    off   -  boundA  unread   revoke
    off   -  boundA  current  revoke
    off   -  boundB  unread   revoke
    off   -  boundB  current  revoke
    off   -  unbound unread   revoke
    off   -  unbound current  revoke
    unknown - empty  unread   revoke
    unknown - empty  current  revoke
    unknown - boundA unread   revoke
    unknown - boundA current  revoke
    unknown - boundB unread   revoke
    unknown - boundB current  revoke
    unknown - unbound unread  revoke
    unknown - unbound current revoke
    on    A  empty   unread   hold
    on    A  empty   current  reconcile
    on    A  boundA  unread   hold
    on    A  boundA  current  reconcile
    on    A  boundB  unread   revoke
    on    A  boundB  current  revoke
    on    A  unbound unread   revoke
    on    A  unbound current  revoke
    off   A  empty   unread   revoke
    off   A  empty   current  revoke
    off   A  boundA  unread   revoke
    off   A  boundA  current  revoke
    off   A  boundB  unread   revoke
    off   A  boundB  current  revoke
    off   A  unbound unread   revoke
    off   A  unbound current  revoke
    unknown A empty  unread   hold
    unknown A empty  current  hold
    unknown A boundA unread   hold
    unknown A boundA current  hold
    unknown A boundB unread   revoke
    unknown A boundB current  revoke
    unknown A unbound unread  revoke
    unknown A unbound current revoke
    """

  @Test func round3_everyInputCombinationDecidesAsTheTableSays() {
    let rows = Self.table.split(separator: "\n").map { $0.split(separator: " ").map(String.init) }
    #expect(rows.count == 3 * 2 * 4 * 2)
    var seen = Set<String>()
    for row in rows {
      let provider = ProviderState(rawValue: row[0])!
      let connection: String? = row[1] == "-" ? nil : row[1]
      let vault: VaultBinding = switch row[2] { case "empty": .empty; case "boundA": .bound("A"); case "boundB": .bound("B"); default: .unbound }
      let view: LoginsView = row[3] == "unread" ? .unread : .current(LoginSet(records: [], present: [:]))
      seen.insert(row[0...3].joined(separator: " "))
      #expect(LoginsRules.decide(provider: provider, connection: connection, vault: vault, view: view).rawValue == row[4], "\(row)")
    }
    #expect(seen.count == rows.count)
  }

  @Test func round3_theActorFollowsTheTableForEveryCombination() async {
    let rows = Self.table.split(separator: "\n").map { $0.split(separator: " ").map(String.init) }
    for row in rows {
      let kit = Kit()
      switch row[2] {
      case "boundA", "boundB":
        await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]), connection: row[2] == "boundA" ? "A" : "B")
      case "unbound":
        var stray = Data("{\"g\":1,\"v\":\"x\",\"p\":\"stray\"}".utf8)
        try! kit.vault.add(VaultItem(id: LoginRecords.recordId(owner: "personal", origin: "https://old.example", username: "x"), version: UUID().uuidString, owner: "personal", origin: "https://old.example", username: "x", profile: "Personal", sealedDigest: String(repeating: "0", count: 64)), secret: &stray)
      default: break
      }
      let binding: VaultBinding = switch row[2] { case "empty": .empty; case "boundA": .bound("A"); case "boundB": .bound("B"); default: .unbound }
      #expect(await kit.mirror.binding() == binding)
      let provider = ProviderState(rawValue: row[0])!
      let connection: String? = row[1] == "-" ? nil : row[1]
      let view: LoginsView = row[3] == "unread" ? .unread : Kit.view([("https://news.example", "bo", "s2")])
      let report = await kit.pass(view, provider: provider, connection: connection, serial: 2)
      #expect(report.decision?.rawValue == row[4], "\(row)")
      let then = row[4] == "revoke" ? LoginsRules.decide(provider: provider, connection: connection, vault: .empty, view: view) : nil
      let left = (try? kit.vault.items()) ?? []
      if row[4] == "reconcile" || then == .reconcile {
        #expect(left.map(\.origin) == ["https://news.example"], "\(row)")
      } else if row[4] == "revoke" {
        #expect(left.isEmpty && (try? kit.vault.manifest()) ?? nil == nil, "\(row)")
      } else {
        #expect(left.count == (row[2] == "empty" ? 0 : 1), "\(row)")
      }
    }
  }
}

@Suite struct LoginMirrorTests {
  @Test func finding2_mirrorsItemsAndRegistersNoIdentitiesUnlessAsked() async {
    let kit = Kit()
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "s1"), ("https://bank.example:8443", "", "s2")]))
    #expect(report.live == 2)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.registry.identities.isEmpty && !kit.events.events.contains { $0.hasPrefix("replace") })
    #expect(kit.events.index("add ada")! < kit.events.lastIndex("manifest 2")!)
    let asked = Kit(registers: true)
    await asked.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    #expect(asked.registry.identities.map(\.origin) == ["https://shop.example"])
  }

  @Test func aTombstoneRemovesTheItem() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")]))
    await kit.pass(Kit.view([("https://news.example", "bo", "s2")]))
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://news.example"])
    #expect((try? kit.vault.manifest())?.live.count == 1)
  }

  @Test func finding9_aPresentLoginWhoseSealIsOversizedOrEmptyKeepsItsGoodItem() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")]))
    let oversized = String(repeating: "s", count: LoginRecords.longestSealed + 1)
    await kit.pass(Kit.view([("https://shop.example", "ada", oversized), ("https://news.example", "bo", "")]))
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == "pw-s2")
    await kit.pass(Kit.view([], extra: [("https://shop.example", "ada"), ("https://news.example", "bo")]))
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1", "present but not eligible to open")
  }

  @Test func finding9_anIncompleteOwnerDeletesNothing() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    await kit.pass(Kit.view([], complete: false))
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func round3_finding9_atTheCapTheVaultNeverGrowsAndKeepsWhatIsStillPresent() async {
    let kit = Kit(mostRecords: 2)
    await kit.pass(Kit.view([("https://a.example", "u", "sA"), ("https://b.example", "u", "sB")]))
    let report = await kit.pass(Kit.view([("https://b.example", "u", "sB2"), ("https://c.example", "u", "sC")], extra: [("https://a.example", "u")]))
    #expect(try! kit.vault.items().count == 2)
    #expect(report.live == 2)
    #expect(kit.vault.password(origin: "https://a.example", username: "u") == "pw-sA")
    #expect(kit.vault.password(origin: "https://b.example", username: "u") == "pw-sB2")
    #expect(kit.vault.password(origin: "https://c.example", username: "u") == nil)
    #expect((try! kit.vault.manifest())?.encoded != nil)
  }

  @Test func round3_finding9_aFullVaultsManifestStaysUnderItsReadLimit() {
    var manifest = MirrorManifest(generation: Int(Int32.max), connection: String(repeating: "c", count: LoginRecords.longestConnection))
    let origin = "https://" + String(repeating: "a", count: LoginOrigin.longest - 8)
    for index in 0..<LoginRecords.mostRecords {
      manifest.live[LoginRecords.recordId(owner: "o\(index)", origin: origin, username: "u")] = LiveEntry(version: UUID().uuidString, origin: origin)
    }
    #expect(manifest.encoded != nil)
  }

  @Test func round3_finding9_anOwnerTheViewLeftOutIsUntouchedAndOnlyAKnownGoneOwnerIsRemoved() async {
    let kit = Kit()
    let last = "zz-owner"
    await kit.pass(.current(LoginRecords.collect(owners: [LoginRecordTests.owner(last, "Last", [("https://shop.example", "ada", "s1")])])))
    var owners = (0..<LoginRecords.mostOwners).map { LoginRecordTests.owner(String(format: "a%03d", $0), "P\($0)", []) }
    owners.append(LoginRecordTests.owner(last, "Last", [("https://shop.example", "ada", "s1")]))
    let cut = LoginRecords.collect(owners: owners)
    #expect(cut.truncated && cut.present[last] == nil)
    await kit.pass(.current(cut))
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1", "a 257th owner sorting earlier doesn't make the cut owner's logins look deleted")
    await kit.pass(.current(LoginRecords.collect(owners: Array(owners.prefix(3)))))
    #expect((try? kit.vault.items()) == [], "an owner missing from a whole view is gone")
  }

  @Test func finding4_aKnownEmptyViewAndAnOwnerThatWentClearTheMirror() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    await kit.pass(Kit.view([]))
    #expect((try? kit.vault.items()) == [])
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    await kit.pass(.current(LoginRecords.collect(owners: [])))
    #expect((try? kit.vault.items()) == [])
  }

  @Test func round3_finding4_aNewConnectionRevokesTheOldVaultBeforeItHasAView() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]), connection: "A", serial: 1)
    let report = await kit.pass(.unread, connection: "B", serial: 2)
    #expect(report.decision == .revoke)
    #expect((try? kit.vault.items()) == [] && (try? kit.vault.manifest()) ?? nil == nil, "gone before B produces a view")
    await kit.pass(Kit.view([("https://news.example", "bo", "s2")]), connection: "B", serial: 2)
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://news.example"])
    #expect((try? kit.vault.manifest())?.connection == "B")
  }

  @Test func aSealThatFailsToOpenKeepsTheGoodItemAndIsCounted() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "bad-new-seal"), ("https://new.example", "cy", "bad")]))
    #expect(report.openFailed == 2)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func aBatchThatOpensNothingDeletesNothing() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")]))
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1-changed"), ("https://news.example", "bo", "s2-changed")]), open: { _ in nil })
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == "pw-s2")
  }

  @Test func finding10_aPasswordTheReaderWouldRejectNeverDisplacesTheLastGoodOne() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let inflated = String(repeating: "\u{1}", count: 4000)
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "s2")]), open: { _ in Data(inflated.utf8) })
    #expect(report.openFailed == 1)
    #expect(VaultSecrets.encode(VaultSecret(generation: 1, version: UUID().uuidString, password: inflated)) == nil)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func aChangedPasswordIsStagedThenSwapped() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let before = try! kit.vault.items()[0]
    await kit.pass(Kit.view([("https://shop.example", "ada", "s2")]))
    #expect(try! kit.vault.items().count == 1)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s2")
    #expect(!(try! kit.vault.manifest()!.isLive(before)))
  }

  @Test func anUnreadViewOrAnUnknownProviderChangesNothing() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    await kit.pass(.unread)
    await kit.pass(Kit.view([]), provider: .unknown)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func round3_finding3_anUnknownProviderNeverMasksALostConnection() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let report = await kit.pass(.unread, provider: .unknown, connection: nil, serial: 2)
    #expect(report.decision == .revoke)
    #expect((try? kit.vault.items()) == [])
  }

  @Test func round3_revocationDeletesEveryItemInOneCallFirstThenTheManifestThenIdentities() async {
    let kit = Kit(registers: true)
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")]))
    #expect(await kit.mirror.revoke(serial: 2))
    let after = kit.since("replace")
    #expect(after == ["delete all", "remove manifest", "remove all"], "\(after)")
    #expect(kit.registry.identities.isEmpty)
  }

  @Test func round3_finding3_aFailedDeleteIsReturnedAndKeptUntilARevokeSucceeds() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    kit.vault.failsDeleteAll = true
    #expect(await kit.mirror.revoke(serial: 2) == false)
    #expect((try? kit.vault.manifest()) ?? nil == nil, "the manifest is gone, so nothing is fillable")
    let report = await kit.pass(.unread, connection: nil, serial: 2)
    #expect(report.leftOnPhone)
    kit.vault.failsDeleteAll = false
    let retried = await kit.pass(.unread, connection: nil, serial: 2)
    #expect(!retried.leftOnPhone)
    #expect((try? kit.vault.items()) == [])
  }

  @Test func round3_finding8_aPendingIdentityCleanupIsFinishedOnTheNextLaunchWithNothingLeft() async {
    let flag = MemoryFlag()
    let first = Kit(registers: true, cleanup: flag)
    await first.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    first.registry.failsRemoveAll = true
    #expect(await first.mirror.revoke(serial: 2), "the items are gone; identities wait")
    #expect(flag.isPending())
    #expect(first.registry.identities.count == 1)
    first.registry.failsRemoveAll = false
    let relaunch = Kit(registers: true, cleanup: flag, registry: first.registry)
    #expect(await relaunch.mirror.binding() == .empty)
    await relaunch.pass(.unread, provider: .unknown, connection: "A", serial: 1)
    #expect(first.registry.identities.isEmpty)
    #expect(!flag.isPending())
  }

  @Test(arguments: ["open", "remove", "replace", "remove all"])
  func round3_finding3_aRevokeArrivingAtAnyAwaitOfAPassLeavesNothingPublished(_ point: String) async {
    var kit = Kit(registers: true)
    if point == "remove" { await kit.pass(Kit.view([("https://gone.example", "zed", "s0")])) }
    if point == "remove all" {
      await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]), serial: 0)
      let flag = MemoryFlag()
      flag.setPending(true)
      kit = Kit(registers: true, cleanup: flag, vault: kit.vault, registry: kit.registry)
    }
    let mirror = kit.mirror
    let fired = Holder()
    kit.registry.during = { name in
      guard name == point, fired.claim() else { return }
      _ = await mirror.revoke(serial: 5)
    }
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "s9"), ("https://news.example", "bo", "s2")]), serial: 1, open: { record in
      if point == "open", fired.claim() { _ = await mirror.revoke(serial: 5) }
      return Data("pw-\(record.sealed)".utf8)
    })
    #expect(fired.used, "\(point)")
    #expect(report.superseded || report.stale || point == "replace", "\(point) \(report)")
    #expect((try? kit.vault.items()) == [], "\(point)")
    #expect((try? kit.vault.manifest()) ?? nil == nil, "\(point)")
    let after = kit.since("remove manifest")
    #expect(!after.contains { $0.hasPrefix("add") || $0.hasPrefix("manifest") }, "\(point) \(after)")
  }

  @Test func round3_aPassFromAnOlderConnectionNeverActs() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]), serial: 1)
    #expect(await kit.mirror.revoke(serial: 2))
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]), serial: 1)
    #expect(report.stale)
    #expect((try? kit.vault.items()) == [])
  }

  @Test func round3_finding6_revokeWaitsForTheExtensionsFinalStepToFinish() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let events = kit.events
    let lock = kit.lock
    Thread {
      _ = lock.held {
        events.add("extension holds")
        Thread.sleep(forTimeInterval: 0.3)
        events.add("extension done")
      }
    }.start()
    for _ in 0..<1_000_000 where events.index("extension holds") == nil { await Task.yield() }
    #expect(events.index("extension holds") != nil)
    #expect(await kit.mirror.revoke(serial: 2))
    let done = events.index("extension done") ?? Int.max, deleted = events.lastIndex("delete all") ?? -1
    #expect(done < deleted, "\(events.events)")
  }

  @Test func turningBackOnStartsANewGenerationAndOldSecretsNeverHandOver() async {
    let kit = Kit()
    let login = Kit.view([("https://shop.example", "ada", "s1")])
    await kit.pass(login)
    let oldItem = try! kit.vault.items()[0]
    let oldSecret = kit.vault.secret(oldItem)!
    await kit.pass(login, provider: .off)
    await kit.pass(login)
    let manifest = try! kit.vault.manifest()
    #expect(!CredentialCheck.handOver(requestOrigin: oldItem.origin, recordId: oldItem.id, item: oldItem, secret: oldSecret, manifest: manifest))
    let item = try! kit.vault.items()[0]
    #expect(CredentialCheck.handOver(requestOrigin: item.origin, recordId: item.id, item: item, secret: kit.vault.secret(item)!, manifest: manifest))
  }

  @Test func aPhoneWithNoPasscodeHoldsNothing() async {
    let kit = Kit()
    kit.vault.hasPasscode = false
    let report = await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    #expect(report.live == 0)
    #expect((try? kit.vault.items()) == [])
    #expect(kit.counts.counts == [.storeFailed])
  }

  @Test func theNextReconcileSweepsVersionsTheManifestDoesNotList() async {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    var stray = Data("{\"g\":1,\"v\":\"x\",\"p\":\"stale\"}".utf8)
    let orphan = VaultItem(id: LoginRecords.recordId(owner: "personal", origin: "https://old.example", username: "x"), version: UUID().uuidString, owner: "personal", origin: "https://old.example", username: "x", profile: "Personal", sealedDigest: String(repeating: "0", count: 64))
    try! kit.vault.add(orphan, secret: &stray)
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://shop.example"])
  }
}

final class Holder: @unchecked Sendable {
  private let lock = NSLock()
  private var taken = false
  var used: Bool { lock.withLock { taken } }
  func claim() -> Bool {
    lock.withLock {
      guard !taken else { return false }
      taken = true
      return true
    }
  }
}

@Suite struct FillGateTests {
  static func live() async -> (VaultItem, VaultSecret, MirrorManifest?, Kit) {
    let kit = Kit()
    await kit.pass(Kit.view([("https://shop.example", "ada", "s1")]))
    let item = try! kit.vault.items()[0]
    return (item, kit.vault.secret(item)!, try! kit.vault.manifest(), kit)
  }

  @Test func finding6_anAuthenticationThatArrivesAfterCancelFillsNothing() async {
    let (item, secret, manifest, _) = await Self.live()
    let gate = FillGate()
    let attempt = gate.begin()!
    gate.cancel()
    #expect(gate.decide(attempt: attempt, authenticated: true, requestOrigin: item.origin, recordId: item.id, item: item, secret: secret, manifest: manifest) == .cancelled)
    #expect(gate.begin() == nil)
  }

  @Test func finding6_anAuthenticationThatArrivesAfterRevocationFillsNothing() async {
    let (item, secret, _, kit) = await Self.live()
    let gate = FillGate()
    let attempt = gate.begin()!
    await kit.mirror.revoke(serial: 2)
    let now = (try? kit.vault.manifest()) ?? nil
    #expect(gate.decide(attempt: attempt, authenticated: true, requestOrigin: item.origin, recordId: item.id, item: now.flatMap { kit.vault.liveItem(id: item.id, in: $0) }, secret: secret, manifest: now) == .refused)
  }

  @Test func finding6_onlyASuccessfulAuthenticationOnceFills() async {
    let (item, secret, manifest, _) = await Self.live()
    let failed = FillGate()
    #expect(failed.decide(attempt: failed.begin()!, authenticated: false, requestOrigin: item.origin, recordId: item.id, item: item, secret: secret, manifest: manifest) == .refused)
    let gate = FillGate()
    let attempt = gate.begin()!
    #expect(gate.decide(attempt: attempt, authenticated: true, requestOrigin: item.origin, recordId: item.id, item: item, secret: secret, manifest: manifest) == .fill)
    #expect(gate.decide(attempt: attempt, authenticated: true, requestOrigin: item.origin, recordId: item.id, item: item, secret: secret, manifest: manifest) == .cancelled)
    let other = FillGate()
    #expect(other.decide(attempt: other.begin()!, authenticated: true, requestOrigin: "https://shop.example:8443", recordId: item.id, item: item, secret: secret, manifest: manifest) == .refused)
  }
}

@Suite struct AutoFillCountsTests {
  static func counts() -> (AutoFillCounts, URL) {
    let directory = FileManager.default.temporaryDirectory.appending(path: "autofill-counts-\(UUID().uuidString)")
    return (AutoFillCounts(directory: directory), directory)
  }

  @Test func finding7_withSharingOffTheExtensionWritesNothing() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(1)
    counts.setWindow(nil)
    counts.add(.fillsList, window: counts.window())
    counts.add(.authCancelled, window: counts.window())
    #expect(((try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? ["missing"]).isEmpty)
    #expect(counts.take(window: 1) == [:])
  }

  @Test func finding7_countsLandOnlyInTheWindowTheyWereMadeIn() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(3)
    counts.add(.fillsSuggestion, window: counts.window())
    counts.add(.fillsSuggestion, window: counts.window())
    counts.add(.authCancelled, window: counts.window())
    #expect(counts.take(window: 3) == [.fillsSuggestion: 2, .authCancelled: 1])
    counts.add(.fillsList, window: counts.window())
    counts.setWindow(4)
    #expect(counts.take(window: 4) == [:], "made while sharing was on in an earlier window")
    counts.add(.fillsList, window: counts.window())
    #expect(counts.take(window: nil) == [:], "sharing turned off before the app took them")
    #expect(counts.window() == 4)
  }

  @Test func round3_finding7_aCountKeepsTheWindowReadWhenItsEventHappened() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(5)
    let atEvent = counts.window()
    counts.setWindow(nil)
    counts.setWindow(6)
    counts.add(.authCancelled, window: atEvent)
    #expect(counts.take(window: 6) == [:], "a cancel begun under window 5 never counts in window 6")
    counts.add(.fillsList, window: counts.window())
    #expect(counts.take(window: 6) == [.fillsList: 1])
  }
}

@Suite struct LoginRecordTests {
  static func owner(_ owner: String, _ name: String, _ logins: [(String, String, String)], complete: Bool = true, extra: [(String, String)] = []) -> OwnerLogins {
    OwnerLogins(owner: owner, ownerName: name, complete: complete, present: logins.map { LoginKeyInput(origin: $0.0, username: $0.1) } + extra.map { LoginKeyInput(origin: $0.0, username: $0.1) }, logins: logins.map { SyncedLoginInput(origin: $0.0, username: $0.1, sealed: $0.2) })
  }

  @Test func linkedOwnersCountOnceAndTwoProfilesWithTheSameLoginStayTwo() {
    let shop = ("https://shop.example", "ada", "sealed-1")
    let set = LoginRecords.collect(owners: [Self.owner("personal", "Personal", [shop]), Self.owner("personal", "Personal", [shop]), Self.owner("work", "Work", [("https://shop.example", "ada", "sealed-2")])])
    #expect(set.records.count == 2)
    #expect(Set(set.records.map(\.profile)) == ["Personal", "Work"])
    #expect(set.records[0].id != set.records[1].id)
  }

  @Test func refusesHostileOriginsUsernamesAndOversizedRecordsBeforeTheyReachTheStore() {
    var logins: [(String, String, String)] = []
    for hostile in HostileCorpus.strings {
      logins.append((hostile, "ada", "sealed"))
      logins.append(("https://\(hostile)", "ada", "sealed"))
      logins.append(("https://shop.example", "a\(hostile)", "sealed"))
    }
    logins.append(("https://shop.example", String(repeating: "u", count: LoginRecords.longestUsername + 1), "sealed"))
    logins.append(("https://shop.example", "big", String(repeating: "s", count: LoginRecords.longestSealed + 1)))
    logins.append(("https://shop.example", "empty", ""))
    let set = LoginRecords.collect(owners: [Self.owner("personal", "Personal\u{202E}\n", logins)])
    for record in set.records {
      #expect(LoginOrigin.fillable(record.origin))
      #expect(LoginRecords.usernameFits(record.username))
    }
    #expect(set.records.allSatisfy { $0.profile == "Personal" })
    #expect(LoginRecords.collect(owners: [Self.owner("../etc", "X", [("https://shop.example", "ada", "s")])]).records.isEmpty)
  }

  @Test func finding10_aLongEmojiProfileNameStaysWithinWhatTheReaderAccepts() {
    let name = String(repeating: "👨‍👩‍👧‍👦", count: 64)
    let shown = LoginRecords.displayName(name)
    #expect(shown.utf8.count <= LoginRecords.longestProfileNameBytes && !shown.isEmpty)
    let set = LoginRecords.collect(owners: [Self.owner("personal", name, [("https://shop.example", "ada", "s")])])
    let record = set.records[0]
    let item = VaultItem(id: record.id, version: UUID().uuidString, owner: record.owner, origin: record.origin, username: record.username, profile: record.profile, sealedDigest: record.sealedDigest)
    #expect(item.isWellFormed)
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
