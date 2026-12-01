import Foundation
import Testing
@testable import ArdiaPasswords

@Suite struct LoginOriginTests {
  static let fine = ["https://shop.example", "https://shop.example:8443", "https://a.b-c.shop.example", "https://xn--bcher-kva.example", "https://my_host.example", "https://shop.example.", "https://192.168.1.10", "https://192.168.1.10:8443", "https://localhost"]

  static let refused = [
    "http://shop.example", "https://shop.example/", "https://shop.example:443", "https://shop.example:0", "https://shop.example:65536", "https://shop.example:08443",
    "https://Shop.example", "https://user@shop.example", "https://user:pass@shop.example", "https://shop.example?next=https://evil.example", "https://shop.example#frag",
    "https://shop.example\\evil.example", "https://shop.example\u{0}.evil.example", "https://shop%2eexample", "https://b\u{fc}cher.example", "https://shop..example",
    "https://-shop.example", "https://shop-.example", "https://.shop.example", "https://[::1]", "https://2130706433", "https://0x7f.0.0.1", "https://127.1",
    "https://127.0.0.01", "https://256.1.1.1", "https://1.2.3.4.5", "https://shop.example\n", " https://shop.example", "https://", "https://:8443", "ftp://shop.example",
    "javascript:alert(1)", "https://\(String(repeating: "a", count: 64)).example", "https://\(Array(repeating: "a", count: 130).joined(separator: "."))",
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

  @Test func hostDropsOnlyTheTrailingDotAndPort() {
    #expect(LoginOrigin.host(of: "https://shop.example.:8443") == "shop.example")
    #expect(LoginOrigin.host(of: "https://192.168.1.10") == "192.168.1.10")
    #expect(LoginOrigin.host(of: "http://shop.example") == nil)
  }
}

@Suite struct LoginRecordTests {
  static func profile(_ owner: String, _ name: String, _ logins: [(String, String, String)]) -> ProfileLogins {
    ProfileLogins(owner: owner, ownerName: name, logins: logins.map { SyncedLoginInput(origin: $0.0, username: $0.1, sealed: $0.2) })
  }

  @Test func linkedProfilesCountOnceAndTwoProfilesWithTheSameLoginStayTwo() {
    let shop = ("https://shop.example", "ada", "sealed-1")
    let records = LoginRecords.collect([
      Self.profile("personal", "Personal", [shop]),
      Self.profile("personal", "Personal", [shop]),
      Self.profile("work", "Work", [("https://shop.example", "ada", "sealed-2")]),
    ])
    #expect(records.count == 2)
    #expect(Set(records.map(\.profile)) == ["Personal", "Work"])
    #expect(records[0].id != records[1].id)
    #expect(records.allSatisfy { LoginRecords.isRecordId($0.id) && !$0.id.contains("shop") })
  }

  @Test func theRecordIdFollowsTheOwnerAndTheExactKeyNotThePassword() {
    let a = LoginRecords.recordId(owner: "personal", origin: "https://shop.example", username: "ada")
    #expect(a == LoginRecords.recordId(owner: "personal", origin: "https://shop.example", username: "ada"))
    #expect(a != LoginRecords.recordId(owner: "work", origin: "https://shop.example", username: "ada"))
    #expect(a != LoginRecords.recordId(owner: "personal", origin: "https://shop.example.", username: "ada"))
    #expect(a != LoginRecords.recordId(owner: "personal", origin: "https://shop.example", username: "Ada"))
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
    let records = LoginRecords.collect([Self.profile("personal", "Personal\u{202E}\n", logins)])
    for record in records {
      #expect(LoginOrigin.fillable(record.origin))
      #expect(LoginRecords.usernameFits(record.username))
      #expect(!record.username.unicodeScalars.contains { [.control, .format, .lineSeparator, .paragraphSeparator].contains($0.properties.generalCategory) && $0.value != 0x200D })
    }
    #expect(records.allSatisfy { $0.profile == "Personal" })
    #expect(LoginRecords.collect([Self.profile("../etc", "X", [("https://shop.example", "ada", "s")])]).isEmpty)
  }

  @Test func aHugePeerSnapshotIsCut() {
    let many = (0..<(LoginRecords.mostRecords + 50)).map { ("https://site\($0).example", "u", "s") }
    #expect(LoginRecords.collect([Self.profile("personal", "Personal", many)]).count == LoginRecords.mostRecords)
  }
}

@Suite struct LoginMirrorTests {
  struct Kit {
    let events = EventLog()
    let vault: MemoryVault
    let registry: FakeRegistry
    let counts = CountLog()

    init() {
      vault = MemoryVault(events: events)
      registry = FakeRegistry(events: events)
    }

    var mirror: LoginMirror {
      let counts = counts
      return LoginMirror(vault: vault, registry: registry, note: { counts.note($0) })
    }
  }

  static func records(_ logins: [(String, String, String)], owner: String = "personal", name: String = "Personal") -> [LoginRecord] {
    LoginRecords.collect([LoginRecordTests.profile(owner, name, logins)])
  }

  static let opener: LoginMirror.Opener = { record in
    record.sealed.hasPrefix("bad") ? nil : Data("pw-\(record.sealed)".utf8)
  }

  @Test func mirrorsAViewWithLoginsAsItemsThenIdentities() async {
    let kit = Kit()
    let report = await kit.mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://bank.example:8443", "", "s2")])), open: Self.opener)
    #expect(report.live == 2)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://bank.example:8443", username: "") == "pw-s2")
    #expect(Set(kit.registry.identities.map(\.origin)) == ["https://shop.example", "https://bank.example:8443"])
    #expect(kit.registry.identities.allSatisfy { LoginRecords.isRecordId($0.recordId) })
    let manifest = try? kit.vault.manifest()
    #expect(manifest?.enabled == true && manifest?.versions.count == 2)
    let e = kit.events
    #expect(e.index("add ada")! < e.lastIndex("manifest on g1 2")!, "items are staged before the manifest makes them live")
    #expect(e.lastIndex("manifest on g1 2")! < e.lastIndex("replace 2")!, "identities follow live items")
  }

  @Test func aTombstoneRemovesTheIdentityThenTheItem() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")])), open: Self.opener)
    let before = kit.events.events.count
    await mirror.run(.on(Self.records([("https://news.example", "bo", "s2")])), open: Self.opener)
    let after = Array(kit.events.events.dropFirst(before))
    #expect(after.prefix(3).map { $0.split(separator: " ").first.map(String.init) ?? "" } == ["manifest", "remove", "delete"], "\(after)")
    #expect(kit.registry.identities.map(\.origin) == ["https://news.example"])
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == nil)
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://news.example"])
    #expect((try? kit.vault.manifest())?.versions.count == 1)
  }

  @Test func aSealThatFailsToOpenKeepsTheGoodItemAndIsCounted() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let report = await mirror.run(.on(Self.records([("https://shop.example", "ada", "bad-new-seal"), ("https://new.example", "cy", "bad")])), open: Self.opener)
    #expect(report.openFailed == 2)
    #expect(kit.counts.counts == [.openFailed, .openFailed])
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.registry.identities.map(\.origin) == ["https://shop.example"])
  }

  @Test func aBatchThatOpensNothingDeletesNothing() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")])), open: Self.opener)
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1-changed"), ("https://news.example", "bo", "s2-changed")])), open: { _ in nil })
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == "pw-s2")
    #expect(kit.registry.identities.count == 2)
  }

  @Test func aChangedPasswordIsStagedThenSwappedSoTheOldVersionNeverMatches() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let before = try! kit.vault.items()[0]
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s2")])), open: Self.opener)
    let items = try! kit.vault.items()
    #expect(items.count == 1)
    #expect(items[0].version != before.version)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s2")
    let manifest = try! kit.vault.manifest()
    #expect(!manifest!.isLive(before))
  }

  @Test func anUnknownViewChangesNothing() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    await mirror.run(.unknown, open: Self.opener)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.registry.identities.count == 1)
  }

  @Test func turningOffRevokesFirstThenClearsIdentitiesAndItems() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let generation = try! kit.vault.manifest()!.generation
    await mirror.run(.off, open: Self.opener)
    let e = kit.events
    #expect(e.lastIndex("manifest off")! < e.lastIndex("remove all")! && e.lastIndex("remove all")! < e.lastIndex("delete all")!, "revoke first, then identities, then items: \(e.events)")
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    kit.registry.failsRemoveAll = true
    await mirror.run(.off, open: Self.opener)
    #expect(generation == 1)
    #expect(try! kit.vault.manifest() == nil, "once every item is gone the revoked manifest goes too, so nothing of the mirror stays in the Keychain")
    #expect((try? kit.vault.items()) == [])
    kit.registry.failsRemoveAll = false
    await mirror.run(.unknown, open: Self.opener)
    #expect(kit.registry.identities.isEmpty)
  }

  @Test func turningBackOnStartsANewGenerationAndOldSecretsNeverHandOver() async {
    let kit = Kit()
    let mirror = kit.mirror
    let login = Self.records([("https://shop.example", "ada", "s1")])
    await mirror.run(.on(login), open: Self.opener)
    let oldItem = try! kit.vault.items()[0]
    let oldSecret = kit.vault.secret(oldItem)!
    await mirror.run(.off, open: Self.opener)
    await mirror.run(.on(login), open: Self.opener)
    let manifest = try! kit.vault.manifest()
    let identity = (recordId: oldItem.id, origin: oldItem.origin, username: oldItem.username)
    #expect(!CredentialCheck.handOver(identity: identity, item: oldItem, secret: oldSecret, manifest: manifest))
    let item = try! kit.vault.items()[0]
    #expect(CredentialCheck.handOver(identity: identity, item: item, secret: kit.vault.secret(item)!, manifest: manifest))
  }

  @Test func theExtensionRefusesAfterRevocationOrForAnotherIdentity() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://bank.example", "ada", "s2")])), open: Self.opener)
    let items = try! kit.vault.items()
    let shop = items.first { $0.origin == "https://shop.example" }!
    let bank = items.first { $0.origin == "https://bank.example" }!
    let manifest = try! kit.vault.manifest()
    let shopSecret = kit.vault.secret(shop)!
    #expect(CredentialCheck.handOver(identity: (shop.id, shop.origin, shop.username), item: shop, secret: shopSecret, manifest: manifest))
    #expect(!CredentialCheck.handOver(identity: (bank.id, bank.origin, bank.username), item: shop, secret: shopSecret, manifest: manifest))
    #expect(!CredentialCheck.handOver(identity: (shop.id, "https://bank.example", shop.username), item: shop, secret: shopSecret, manifest: manifest))
    #expect(!CredentialCheck.handOver(identity: (shop.id, shop.origin, shop.username), item: shop, secret: shopSecret, manifest: nil))
    await mirror.run(.off, open: Self.opener)
    #expect(!CredentialCheck.handOver(identity: (shop.id, shop.origin, shop.username), item: shop, secret: shopSecret, manifest: try! kit.vault.manifest()))
    #expect(!CredentialCheck.handOver(identity: (shop.id, shop.origin, shop.username), item: shop, secret: shopSecret, manifest: MirrorManifest(enabled: false, generation: 1, versions: [shop.id: shop.version])))
  }

  @Test func aPhoneWithNoPasscodeHoldsNothing() async {
    let kit = Kit()
    kit.vault.hasPasscode = false
    let report = await kit.mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    #expect(report.live == 0)
    #expect((try? kit.vault.items()) == [])
    #expect(kit.registry.identities.isEmpty)
    #expect(kit.counts.counts == [.storeFailed])
  }

  @Test func aStoreFailureNeverRegistersAnIdentityWithoutItsItem() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    kit.vault.failsAdds = true
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://new.example", "bo", "s2")])), open: Self.opener)
    #expect(kit.registry.identities.map(\.origin) == ["https://shop.example"])
    kit.vault.failsAdds = false
    kit.vault.failsManifestWrites = true
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1"), ("https://new.example", "bo", "s2")])), open: Self.opener)
    #expect(kit.registry.identities.map(\.origin) == ["https://shop.example"])
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://shop.example"])
  }

  @Test func startupDropsOrphanItemsAndRestoresIdentitiesToTheManifest() async {
    let kit = Kit()
    let mirror = kit.mirror
    await mirror.run(.on(Self.records([("https://shop.example", "ada", "s1")])), open: Self.opener)
    var stray = Data("{\"g\":1,\"v\":\"x\",\"p\":\"stale\"}".utf8)
    let orphan = VaultItem(id: LoginRecords.recordId(owner: "personal", origin: "https://old.example", username: "x"), version: UUID().uuidString, origin: "https://old.example", username: "x", profile: "Personal", sealedDigest: String(repeating: "0", count: 64))
    try! kit.vault.add(orphan, secret: &stray)
    try! await kit.registry.replace(with: [LoginIdentity(orphan)])
    await mirror.run(.unknown, open: Self.opener)
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://shop.example"])
    #expect(kit.registry.identities.map(\.origin) == ["https://shop.example"])
  }
}

@Suite struct LoginPickerTests {
  @Test func listsOnlyLiveItemsMatchingSiteFirstAndNeverLoadsPasswords() async {
    let vault = MemoryVault()
    let mirror = LoginMirror(vault: vault, registry: FakeRegistry())
    await mirror.run(.on(LoginRecords.collect([
      LoginRecordTests.profile("personal", "Personal", [("https://a.example", "zed", "s1"), ("https://shop.example", "ada", "s2"), ("https://login.shop.example", "bo", "s3")]),
      LoginRecordTests.profile("work", "Work", [("https://shop.example", "ada", "s4")]),
    ])), open: LoginMirrorTests.opener)
    let items = try! vault.items()
    let manifest = try! vault.manifest()
    let requested = [RequestedSite.from(identifier: "https://shop.example/login?next=1", isDomain: false)!]
    let rows = LoginPicker.rows(items: items, manifest: manifest, requested: requested, search: "")
    #expect(rows.map { "\($0.host) \($0.item.username) \($0.item.profile) \($0.matchesRequest)" } == [
      "login.shop.example bo Personal true", "shop.example ada Personal true", "shop.example ada Work true", "a.example zed Personal false",
    ])
    #expect(LoginPicker.rows(items: items, manifest: manifest, requested: [], search: "WORK").map(\.item.profile) == ["Work"])
    #expect(LoginPicker.rows(items: items, manifest: MirrorManifest.revoked, requested: requested, search: "").isEmpty)
    #expect(RequestedSite.from(identifier: "http://shop.example/", isDomain: false) == nil)
    #expect(RequestedSite.from(identifier: "shop.example", isDomain: true)?.host == "shop.example")
  }
}

@Suite struct AutoFillCountsTests {
  @Test func countsLandOnceAndAreCapped() throws {
    let directory = FileManager.default.temporaryDirectory.appending(path: "autofill-counts-\(UUID().uuidString)")
    defer { try? FileManager.default.removeItem(at: directory) }
    let counts = AutoFillCounts(directory: directory)
    counts.add(.fillsSuggestion)
    counts.add(.fillsSuggestion)
    counts.add(.authCancelled)
    try "x".write(to: directory.appending(path: "stray.file"), atomically: true, encoding: .utf8)
    #expect(counts.take() == [.fillsSuggestion: 2, .authCancelled: 1])
    #expect(counts.take() == [:])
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
