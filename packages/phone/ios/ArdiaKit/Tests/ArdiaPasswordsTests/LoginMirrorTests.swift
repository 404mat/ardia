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
    let kit = LoginMirrorTests.Kit()
    await kit.mirror.run(.on(LoginMirrorTests.set([(Self.saved, "ada", "s1"), ("https://shop.example.", "dot", "s2")])), open: LoginMirrorTests.opener)
    let items = try! kit.vault.items()
    let manifest = try! kit.vault.manifest()
    let item = items.first { $0.origin == Self.saved }!
    let dotted = items.first { $0.origin == "https://shop.example." }!
    let secret = kit.vault.secret(item)!
    func hands(_ request: String?) -> Bool { CredentialCheck.handOver(requestOrigin: request, recordId: item.id, item: item, secret: secret, manifest: manifest) }
    #expect(hands(Self.origin([("https://shop.example:8443/login", true)])))
    for page in ["https://shop.example/login", "https://shop.example:9443/login", "https://login.shop.example:8443/", "https://example:8443/", "https://other.example:8443/", "https://shop.example.:8443/"] {
      #expect(!hands(Self.origin([(page, true)])), "\(page)")
    }
    #expect(!hands(Self.origin([("http://shop.example:8443/", true)])))
    #expect(!hands(Self.origin([("shop.example", false)])))
    #expect(!hands(nil))
    #expect(!CredentialCheck.handOver(requestOrigin: Self.origin([("https://shop.example/", true)]), recordId: dotted.id, item: dotted, secret: kit.vault.secret(dotted)!, manifest: manifest), "no trailing-dot folding")
  }

  @Test func thePickerListsOnlyExactMatchesAndOtherwiseNothing() async {
    let kit = LoginMirrorTests.Kit()
    await kit.mirror.run(.on(LoginMirrorTests.set([(Self.saved, "ada", "s1"), ("https://shop.example", "bo", "s2"), ("https://login.shop.example:8443", "cy", "s3")])), open: LoginMirrorTests.opener)
    let items = try! kit.vault.items()
    let manifest = try! kit.vault.manifest()
    #expect(LoginPicker.rows(items: items, manifest: manifest, requestOrigin: Self.saved, search: "").map(\.item.username) == ["ada"])
    #expect(LoginPicker.rows(items: items, manifest: manifest, requestOrigin: Self.origin([("https://shop.example.com:8443/", true)]), search: "").isEmpty)
    #expect(LoginPicker.rows(items: items, manifest: manifest, requestOrigin: nil, search: "").isEmpty)
    #expect(LoginPicker.rows(items: items, manifest: MirrorManifest(enabled: false, generation: 9, connection: "c", versions: manifest!.versions), requestOrigin: Self.saved, search: "").isEmpty)
  }
}

@Suite struct LoginRecordTests {
  static func owner(_ owner: String, _ name: String, _ logins: [(String, String, String)], complete: Bool = true, extra: [(String, String)] = []) -> OwnerLogins {
    OwnerLogins(owner: owner, ownerName: name, complete: complete, present: logins.map { LoginKeyInput(origin: $0.0, username: $0.1) } + extra.map { LoginKeyInput(origin: $0.0, username: $0.1) }, logins: logins.map { SyncedLoginInput(origin: $0.0, username: $0.1, sealed: $0.2) })
  }

  @Test func linkedOwnersCountOnceAndTwoProfilesWithTheSameLoginStayTwo() {
    let shop = ("https://shop.example", "ada", "sealed-1")
    let set = LoginRecords.collect(connection: "chain.device", owners: [Self.owner("personal", "Personal", [shop]), Self.owner("personal", "Personal", [shop]), Self.owner("work", "Work", [("https://shop.example", "ada", "sealed-2")])])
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
    let set = LoginRecords.collect(connection: "chain.device", owners: [Self.owner("personal", "Personal\u{202E}\n", logins)])
    for record in set.records {
      #expect(LoginOrigin.fillable(record.origin))
      #expect(LoginRecords.usernameFits(record.username))
    }
    #expect(set.records.allSatisfy { $0.profile == "Personal" })
    #expect(LoginRecords.collect(connection: "chain.device", owners: [Self.owner("../etc", "X", [("https://shop.example", "ada", "s")])]).records.isEmpty)
  }

  @Test func finding10_aLongEmojiProfileNameStaysWithinWhatTheReaderAccepts() {
    let name = String(repeating: "👨‍👩‍👧‍👦", count: 64)
    let shown = LoginRecords.displayName(name)
    #expect(shown.utf8.count <= LoginRecords.longestProfileNameBytes && !shown.isEmpty)
    let set = LoginRecords.collect(connection: "c", owners: [Self.owner("personal", name, [("https://shop.example", "ada", "s")])])
    let record = set.records[0]
    let item = VaultItem(id: record.id, version: UUID().uuidString, owner: record.owner, origin: record.origin, username: record.username, profile: record.profile, sealedDigest: record.sealedDigest)
    #expect(item.isWellFormed)
  }
}

@Suite struct LoginMirrorTests {
  struct Kit {
    let events = EventLog()
    let vault: MemoryVault
    let registry: FakeRegistry
    let counts = CountLog()
    let mirror: LoginMirror

    init(registers: Bool = false, mostRecords: Int = LoginRecords.mostRecords) {
      vault = MemoryVault(events: events)
      registry = FakeRegistry(events: events)
      let counts = counts
      mirror = LoginMirror(vault: vault, registry: registry, registersIdentities: registers, mostRecords: mostRecords, note: { counts.note($0) })
    }
  }

  static func set(_ logins: [(String, String, String)], owner: String = "personal", name: String = "Personal", connection: String = "chain.device", extra: [(String, String)] = [], complete: Bool = true) -> LoginSet {
    LoginRecords.collect(connection: connection, owners: [LoginRecordTests.owner(owner, name, logins, complete: complete, extra: extra)])
  }

  static let opener: LoginMirror.Opener = { record in
    record.sealed.hasPrefix("bad") ? nil : Data("pw-\(record.sealed)".utf8)
  }

  @Test func finding2_mirrorsItemsAndRegistersNoIdentitiesUnlessAsked() async {
    let kit = Kit()
    let report = await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1"), ("https://bank.example:8443", "", "s2")])), open: Self.opener)
    #expect(report.live == 2)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.registry.identities.isEmpty && !kit.events.events.contains { $0.hasPrefix("replace") })
    #expect(kit.events.index("add ada")! < kit.events.lastIndex("manifest on g1 2")!)
    let asked = Kit(registers: true)
    await asked.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    #expect(asked.registry.identities.map(\.origin) == ["https://shop.example"])
    #expect(try! asked.vault.manifest()!.registered)
  }

  @Test func aTombstoneRemovesTheItem() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")])), open: Self.opener)
    await kit.mirror.run(.on(Self.set([("https://news.example", "bo", "s2")])), open: Self.opener)
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://news.example"])
    #expect((try? kit.vault.manifest())?.versions.count == 1)
  }

  @Test func finding9_aPresentLoginWhoseSealIsOversizedOrEmptyKeepsItsGoodItem() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")])), open: Self.opener)
    let oversized = String(repeating: "s", count: LoginRecords.longestSealed + 1)
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", oversized), ("https://news.example", "bo", "")])), open: Self.opener)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == "pw-s2")
    await kit.mirror.run(.on(Self.set([], extra: [("https://shop.example", "ada"), ("https://news.example", "bo")])), open: Self.opener)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1", "present but not eligible to open")
  }

  @Test func finding9_anIncompleteOwnerDeletesNothing() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    await kit.mirror.run(.on(Self.set([], complete: false)), open: Self.opener)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func finding9_theCapKeepsWhatIsAlreadyMirrored() async {
    let kit = Kit(mostRecords: 2)
    await kit.mirror.run(.on(Self.set([("https://a.example", "u", "s1"), ("https://b.example", "u", "s2")])), open: Self.opener)
    let before = try! kit.vault.items().map(\.version).sorted()
    await kit.mirror.run(.on(Self.set([("https://0.example", "u", "s0"), ("https://1.example", "u", "s9"), ("https://a.example", "u", "s1"), ("https://b.example", "u", "s2")])), open: Self.opener)
    #expect(try! kit.vault.items().map(\.version).sorted() == before)
    #expect(kit.vault.password(origin: "https://0.example", username: "u") == nil)
  }

  @Test func finding4_aKnownEmptyViewAndAnOwnerThatWentClearTheMirror() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    await kit.mirror.run(.on(Self.set([])), open: Self.opener)
    #expect((try? kit.vault.items()) == [])
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    await kit.mirror.run(.on(LoginSet(connection: "chain.device", records: [], present: [:])), open: Self.opener)
    #expect((try? kit.vault.items()) == [])
  }

  @Test func finding4_aNewConnectionRevokesTheOldVaultBeforeItsFirstView() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")], connection: "chainA.device1")), open: Self.opener)
    let old = try! kit.vault.items()[0]
    await kit.mirror.run(.on(Self.set([("https://news.example", "bo", "s2")], connection: "chainB.device2")), open: Self.opener)
    let e = kit.events
    let off = e.lastIndex("manifest off") ?? Int.max, cleared = e.lastIndex("delete all") ?? Int.max, added = e.lastIndex("add bo") ?? -1
    #expect(off < cleared && cleared < added, "\(e.events)")
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://news.example"])
    let manifest = (try? kit.vault.manifest()) ?? nil
    #expect(manifest?.connection == "chainB.device2")
    #expect(manifest?.isLive(old) == false)
  }

  @Test func aSealThatFailsToOpenKeepsTheGoodItemAndIsCounted() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let report = await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "bad-new-seal"), ("https://new.example", "cy", "bad")])), open: Self.opener)
    #expect(report.openFailed == 2)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func aBatchThatOpensNothingDeletesNothing() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1"), ("https://news.example", "bo", "s2")])), open: Self.opener)
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1-changed"), ("https://news.example", "bo", "s2-changed")])), open: { _ in nil })
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == "pw-s2")
  }

  @Test func finding10_aPasswordTheReaderWouldRejectNeverDisplacesTheLastGoodOne() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let inflated = String(repeating: "\u{1}", count: 4000)
    let report = await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s2")])), open: { _ in Data(inflated.utf8) })
    #expect(report.openFailed == 1)
    #expect(VaultSecrets.encode(VaultSecret(generation: 1, version: UUID().uuidString, password: inflated)) == nil)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func aChangedPasswordIsStagedThenSwapped() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let before = try! kit.vault.items()[0]
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s2")])), open: Self.opener)
    #expect(try! kit.vault.items().count == 1)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s2")
    #expect(!(try! kit.vault.manifest()!.isLive(before)))
  }

  @Test func anUnknownViewChangesNothing() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    await kit.mirror.run(.unknown, open: Self.opener)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == "pw-s1")
  }

  @Test func revocationTurnsTheManifestOffFirstThenIdentitiesThenItemsThenTheManifest() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    #expect(await kit.mirror.revoke())
    let e = kit.events
    #expect(e.lastIndex("manifest off")! < e.lastIndex("remove all")! && e.lastIndex("remove all")! < e.lastIndex("delete all")!, "\(e.events)")
    #expect(try! kit.vault.manifest() == nil)
    #expect((try? kit.vault.items()) == [])
  }

  @Test func finding3_aDisableDuringARunMeansThatRunNeverPublishes() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    let mirror = kit.mirror
    let report = await mirror.run(.on(Self.set([("https://shop.example", "ada", "s2"), ("https://news.example", "bo", "s3")])), open: { record in
      _ = await mirror.disable()
      return Data("pw-\(record.sealed)".utf8)
    })
    #expect(report.superseded)
    let manifest = try! kit.vault.manifest()
    #expect(manifest?.enabled != true)
    #expect(kit.vault.password(origin: "https://shop.example", username: "ada") == nil)
    #expect(kit.vault.password(origin: "https://news.example", username: "bo") == nil)
    #expect(!kit.events.events.drop { !$0.hasPrefix("manifest off") }.contains { $0.hasPrefix("manifest on") })
  }

  @Test func finding8_aFailedIdentityCleanupIsRetriedOnTheNextOffRun() async {
    let kit = Kit(registers: true)
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    kit.registry.failsRemoveAll = true
    await kit.mirror.run(.off, open: Self.opener)
    #expect((try? kit.vault.items()) == [])
    #expect(try! kit.vault.manifest().map { !$0.enabled && $0.registered } == true, "kept to retry")
    #expect(kit.registry.identities.count == 1)
    kit.registry.failsRemoveAll = false
    await kit.mirror.run(.off, open: Self.opener)
    #expect(kit.registry.identities.isEmpty)
    #expect(try! kit.vault.manifest() == nil)
  }

  @Test func turningBackOnStartsANewGenerationAndOldSecretsNeverHandOver() async {
    let kit = Kit()
    let login = Self.set([("https://shop.example", "ada", "s1")])
    await kit.mirror.run(.on(login), open: Self.opener)
    let oldItem = try! kit.vault.items()[0]
    let oldSecret = kit.vault.secret(oldItem)!
    await kit.mirror.run(.off, open: Self.opener)
    await kit.mirror.run(.on(login), open: Self.opener)
    let manifest = try! kit.vault.manifest()
    #expect(!CredentialCheck.handOver(requestOrigin: oldItem.origin, recordId: oldItem.id, item: oldItem, secret: oldSecret, manifest: manifest))
    let item = try! kit.vault.items()[0]
    #expect(CredentialCheck.handOver(requestOrigin: item.origin, recordId: item.id, item: item, secret: kit.vault.secret(item)!, manifest: manifest))
  }

  @Test func aPhoneWithNoPasscodeHoldsNothing() async {
    let kit = Kit()
    kit.vault.hasPasscode = false
    let report = await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    #expect(report.live == 0)
    #expect((try? kit.vault.items()) == [])
    #expect(kit.counts.counts == [.storeFailed])
  }

  @Test func startupDropsOrphanItems() async {
    let kit = Kit()
    await kit.mirror.run(.on(Self.set([("https://shop.example", "ada", "s1")])), open: Self.opener)
    var stray = Data("{\"g\":1,\"v\":\"x\",\"p\":\"stale\"}".utf8)
    let orphan = VaultItem(id: LoginRecords.recordId(owner: "personal", origin: "https://old.example", username: "x"), version: UUID().uuidString, owner: "personal", origin: "https://old.example", username: "x", profile: "Personal", sealedDigest: String(repeating: "0", count: 64))
    try! kit.vault.add(orphan, secret: &stray)
    await kit.mirror.run(.unknown, open: Self.opener)
    #expect((try? kit.vault.items())?.map(\.origin) == ["https://shop.example"])
  }
}

@Suite struct FillGateTests {
  static func live() async -> (VaultItem, VaultSecret, MirrorManifest?, LoginMirrorTests.Kit) {
    let kit = LoginMirrorTests.Kit()
    await kit.mirror.run(.on(LoginMirrorTests.set([("https://shop.example", "ada", "s1")])), open: LoginMirrorTests.opener)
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
    await kit.mirror.run(.off, open: LoginMirrorTests.opener)
    let now = try! kit.vault.manifest()
    #expect(gate.decide(attempt: attempt, authenticated: true, requestOrigin: item.origin, recordId: item.id, item: (try? kit.vault.item(id: item.id, version: item.version)) ?? nil, secret: secret, manifest: now) == .refused)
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
    counts.add(.fillsList)
    counts.add(.authCancelled)
    #expect(((try? FileManager.default.contentsOfDirectory(atPath: directory.path)) ?? ["missing"]).isEmpty)
    #expect(counts.take(window: 1) == [:])
  }

  @Test func finding7_countsLandOnlyInTheWindowTheyWereMadeIn() {
    let (counts, directory) = Self.counts()
    defer { try? FileManager.default.removeItem(at: directory) }
    counts.setWindow(3)
    counts.add(.fillsSuggestion)
    counts.add(.fillsSuggestion)
    counts.add(.authCancelled)
    #expect(counts.take(window: 3) == [.fillsSuggestion: 2, .authCancelled: 1])
    counts.add(.fillsList)
    counts.setWindow(4)
    #expect(counts.take(window: 4) == [:], "made while sharing was on in an earlier window")
    counts.add(.fillsList)
    #expect(counts.take(window: nil) == [:], "sharing turned off before the app took them")
    #expect(counts.window() == 4)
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
