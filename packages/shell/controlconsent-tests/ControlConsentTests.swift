import ArdiaControlConsentCore
import Foundation
import XCTest

final class ControlConsentTests: XCTestCase {
  private var scratch: URL!

  override func setUpWithError() throws {
    scratch = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("acc-\(getpid())-\(UInt32.random(in: 0...UInt32.max))")
    try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: scratch)
  }

  private func book(_ store: ControlConsentStore?) -> ControlConsentBook { ControlConsentBook(store: store, now: { Date(timeIntervalSince1970: 100) }) }

  func testAnEmptyStoreGrantsNothing() {
    let read = book(FileConsentStore(directory: scratch)).read()
    XCTAssertEqual(read["status"] as? String, "ok")
    XCTAssertEqual(read["cliControl"] as? Bool, false)
    XCTAssertEqual(read["allowJavaScriptFromAppleEvents"] as? Bool, false)
    XCTAssertEqual(read["store"] as? String, "testFile")
    XCTAssertEqual(read["recorded"] as? Bool, false)
  }

  func testAWriteIsReadBackAndKeepsTheOtherConsent() {
    let consent = book(FileConsentStore(directory: scratch))
    XCTAssertEqual(consent.write(["cliControl": true])["cliControl"] as? Bool, true)
    XCTAssertEqual(consent.read()["recorded"] as? Bool, true)
    let both = consent.write(["allowJavaScriptFromAppleEvents": true])
    XCTAssertEqual(both["cliControl"] as? Bool, true)
    XCTAssertEqual(both["allowJavaScriptFromAppleEvents"] as? Bool, true)
    let off = consent.write(["cliControl": false])
    XCTAssertEqual(off["cliControl"] as? Bool, false)
    XCTAssertEqual(off["allowJavaScriptFromAppleEvents"] as? Bool, true)
    XCTAssertEqual(book(FileConsentStore(directory: scratch)).read()["allowJavaScriptFromAppleEvents"] as? Bool, true)
  }

  func testWrongKeysAndValuesAreRefusedAndNothingIsWritten() {
    let consent = book(FileConsentStore(directory: scratch))
    for grant: [String: Any] in [["showCliPill": true], ["cliControl": 1], ["cliControl": "true"], ["cliControl": NSNull()], ["__proto__": true]] {
      XCTAssertEqual(consent.write(grant)["status"] as? String, "refused", "\(grant)")
    }
    XCTAssertFalse(FileManager.default.fileExists(atPath: scratch.appendingPathComponent(FileConsentStore.fileName).path))
  }

  func testAnUnreadableRecordFailsClosed() throws {
    for body in ["{", "[]", "{\"version\":2,\"cliControl\":true}", "{\"version\":1,\"cliControl\":1}", "{\"version\":1,\"cliControl\":\"yes\"}"] {
      try Data(body.utf8).write(to: scratch.appendingPathComponent(FileConsentStore.fileName))
      let consent = book(FileConsentStore(directory: scratch))
      XCTAssertEqual(consent.read()["status"] as? String, "unavailable", body)
      XCTAssertEqual(consent.write(["cliControl": true])["status"] as? String, "unavailable", body)
      XCTAssertNil(consent.read()["cliControl"], body)
    }
  }

  func testNoStoreFailsClosed() {
    let consent = ControlConsentBook(store: nil, unavailable: "nowhere to keep it")
    XCTAssertEqual(consent.read()["status"] as? String, "unavailable")
    XCTAssertEqual(consent.write(["cliControl": true])["reason"] as? String, "nowhere to keep it")
  }

  func testAFailedSaveReportsUnavailable() {
    struct Refusing: ControlConsentStore {
      var kind: String { "keychain" }
      func load() -> Result<ControlConsentRecord, ControlConsentFailure> { .success(.empty) }
      func save(_ record: ControlConsentRecord) -> ControlConsentFailure? { ControlConsentFailure("locked") }
    }
    let answer = book(Refusing()).write(["cliControl": true])
    XCTAssertEqual(answer["status"] as? String, "unavailable")
    XCTAssertEqual(answer["reason"] as? String, "locked")
  }

  func testAnExplicitRefusalIsRecorded() {
    let consent = book(FileConsentStore(directory: scratch))
    XCTAssertEqual(consent.write(["cliControl": false])["recorded"] as? Bool, true)
    XCTAssertEqual(consent.read()["cliControl"] as? Bool, false)
  }

  func testTheRecordRoundTrips() {
    let record = ControlConsentRecord(granted: [.cliControl: true, .allowJavaScriptFromAppleEvents: false], at: 5)
    XCTAssertEqual(ControlConsentRecord(data: record.data), record)
  }
}
