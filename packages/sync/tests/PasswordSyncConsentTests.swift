import Foundation
import XCTest
@testable import ArdiaSyncCore

private final class MemoryKeyStore: SyncKeyStore {
  var items: [String: Data] = [:]
  var refuseWrites = false

  func load(account: String) -> Data? { items[account] }

  func save(_ secret: Data, account: String) -> Bool {
    guard !refuseWrites else { return false }
    items[account] = secret
    return true
  }

  func delete(account: String) { items.removeValue(forKey: account) }
}

final class PasswordSyncConsentTests: XCTestCase {
  private let chain = "aaaaaaaaaaaaaaaaaaaaaaaaaa"
  private let otherChain = "bbbbbbbbbbbbbbbbbbbbbbbbbb"

  func testNothingIsAllowedUntilGranted() {
    let consent = PasswordSyncConsent(store: MemoryKeyStore())
    XCTAssertNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
  }

  func testAGrantIsBoundToItsChainProfileAndScope() throws {
    let store = MemoryKeyStore()
    let consent = PasswordSyncConsent(store: store)
    let binding = try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "work", scope: "p:one"))
    XCTAssertTrue(consent.grant(binding))
    XCTAssertNotNil(consent.ticket(chain: chain, profile: "work", scope: "p:one"))
    XCTAssertNil(consent.ticket(chain: otherChain, profile: "work", scope: "p:one"))
    XCTAssertNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
    XCTAssertNil(consent.ticket(chain: chain, profile: "work", scope: "p:two"))
    XCTAssertNotNil(PasswordSyncConsent(store: store).ticket(chain: chain, profile: "work", scope: "p:one"))
  }

  func testRevokingCancelsWorkAlreadyQueued() throws {
    let consent = PasswordSyncConsent(store: MemoryKeyStore())
    XCTAssertTrue(consent.grant(try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "", scope: "p:one"))))
    XCTAssertTrue(consent.grant(try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "", scope: "p:two"))))
    let queued = try XCTUnwrap(consent.ticket(chain: chain, profile: "", scope: "p:one"))
    let other = try XCTUnwrap(consent.ticket(chain: chain, profile: "", scope: "p:two"))
    consent.revoke(profile: "", scope: "p:one")
    XCTAssertFalse(consent.holds(queued))
    XCTAssertFalse(consent.holds(other))
    XCTAssertNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
    XCTAssertTrue(consent.holds(try XCTUnwrap(consent.ticket(chain: chain, profile: "", scope: "p:two"))))
  }

  func testAKeyChangeCancelsQueuedWorkButKeepsGrants() throws {
    let consent = PasswordSyncConsent(store: MemoryKeyStore())
    XCTAssertTrue(consent.grant(try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "", scope: "p:one"))))
    let queued = try XCTUnwrap(consent.ticket(chain: chain, profile: "", scope: "p:one"))
    consent.cancelQueued()
    XCTAssertFalse(consent.holds(queued))
    XCTAssertNotNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
  }

  func testForgettingTheKeyRevokesEveryGrant() throws {
    let store = MemoryKeyStore()
    let consent = PasswordSyncConsent(store: store)
    XCTAssertTrue(consent.grant(try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "", scope: "p:one"))))
    consent.revokeAll()
    XCTAssertNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
    XCTAssertNil(store.items[PasswordSyncConsent.account])
    XCTAssertNil(PasswordSyncConsent(store: store).ticket(chain: chain, profile: "", scope: "p:one"))
  }

  func testAGrantThatCannotBeSavedIsNotGiven() throws {
    let store = MemoryKeyStore()
    store.refuseWrites = true
    let consent = PasswordSyncConsent(store: store)
    XCTAssertFalse(consent.grant(try XCTUnwrap(PasswordSyncConsent.binding(chain: chain, profile: "", scope: "p:one"))))
    XCTAssertNil(consent.ticket(chain: chain, profile: "", scope: "p:one"))
  }

  func testMalformedBindingsAndRecordsAreRefused() {
    XCTAssertNil(PasswordSyncConsent.binding(chain: "", profile: "", scope: "p:one"))
    XCTAssertNil(PasswordSyncConsent.binding(chain: chain, profile: "", scope: ""))
    XCTAssertNil(PasswordSyncConsent.binding(chain: chain, profile: "a\u{0}b", scope: "p:one"))
    XCTAssertNil(PasswordSyncConsent.binding(chain: chain, profile: String(repeating: "x", count: 257), scope: "p:one"))
    let store = MemoryKeyStore()
    store.items[PasswordSyncConsent.account] = Data("{\"not\":\"a list\"}".utf8)
    XCTAssertNil(PasswordSyncConsent(store: store).ticket(chain: chain, profile: "", scope: "p:one"))
    store.items[PasswordSyncConsent.account] = Data("[\"\(chain)\"]".utf8)
    XCTAssertNil(PasswordSyncConsent(store: store).ticket(chain: chain, profile: "", scope: "p:one"))
  }

  func testWriteResultsKeepConflictsApartFromFailures() {
    XCTAssertEqual(SyncedPasswordWrite.of(nil), "saved")
    XCTAssertEqual(SyncedPasswordWrite.of("conflict"), "conflict")
    XCTAssertEqual(SyncedPasswordWrite.of("storage_error"), "failed")
    XCTAssertEqual(SyncedPasswordWrite.of("closed"), "failed")
  }
}
