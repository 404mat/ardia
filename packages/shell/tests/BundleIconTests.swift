import AppKit
import XCTest
@testable import ArdiaUpdaterCore

final class BundleIconTests: XCTestCase {
  private var bundle: String!
  private var suite: String!
  private var defaults: UserDefaults!
  private var calls: [String] = []
  private var failing = false

  override func setUpWithError() throws {
    bundle = NSTemporaryDirectory() + "BundleIconTests-\(UUID().uuidString)/Ardia.app"
    try FileManager.default.createDirectory(atPath: bundle, withIntermediateDirectories: true)
    suite = "com.ardia.bundle-icon-test-\(UUID().uuidString)"
    defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    calls = []
    failing = false
  }

  override func tearDownWithError() throws {
    defaults.removePersistentDomain(forName: suite)
    try? FileManager.default.removeItem(atPath: (bundle as NSString).deletingLastPathComponent)
  }

  private var iconFile: String { (bundle as NSString).appendingPathComponent(BundleIcon.customIconFile) }

  private func writer() -> BundleIconWriter {
    BundleIconWriter(path: bundle, defaults: defaults) { [unowned self] image, path in
      calls.append(image == nil ? "clear" : "write")
      if failing { return false }
      if image == nil {
        try? FileManager.default.removeItem(atPath: iconFile)
      } else {
        FileManager.default.createFile(atPath: (path as NSString).appendingPathComponent(BundleIcon.customIconFile), contents: Data())
      }
      return true
    }
  }

  private func sync(_ writer: BundleIconWriter, _ shown: String) -> (BundleIcon.Step, Bool) {
    let finished = expectation(description: "sync \(shown)")
    var result: (BundleIcon.Step, Bool) = (.keep, false)
    writer.sync(shown: shown, image: shown == "default" ? nil : NSImage(size: NSSize(width: 16, height: 16))) {
      result = ($0, $1)
      finished.fulfill()
    }
    wait(for: [finished], timeout: 5)
    return result
  }

  func testStepsCoverEveryStateOfTheBundle() {
    let cases: [(String, String?, Bool, BundleIcon.Step)] = [
      ("plum", nil, false, .write),
      ("plum", nil, true, .write),
      ("plum", "plum", true, .keep),
      ("plum", "plum", false, .write),
      ("plum", "mono", true, .write),
      ("default", nil, false, .keep),
      ("default", nil, true, .keep),
      ("default", "plum", true, .clear),
      ("default", "plum", false, .forget),
    ]
    for (shown, stamped, onDisk, step) in cases {
      XCTAssertEqual(BundleIcon.step(shown: shown, stamped: stamped, onDisk: onDisk), step, "\(shown) stamped \(stamped ?? "nil") on disk \(onDisk)")
    }
  }

  func testAPickIsWrittenOnceThenKeptAndDefaultRemovesIt() {
    let writer = writer()
    XCTAssertEqual(writer.state(shown: "plum"), "missing")
    XCTAssertTrue(sync(writer, "plum") == (.write, true))
    XCTAssertEqual(writer.state(shown: "plum"), "picked")
    XCTAssertTrue(sync(writer, "plum") == (.keep, true))
    XCTAssertTrue(sync(writer, "mono") == (.write, true))
    XCTAssertTrue(sync(writer, "default") == (.clear, true))
    XCTAssertFalse(FileManager.default.fileExists(atPath: iconFile))
    XCTAssertNil(defaults.dictionary(forKey: BundleIcon.stampsKey))
    XCTAssertEqual(writer.state(shown: "default"), "default")
    XCTAssertEqual(calls, ["write", "write", "clear"])
  }

  func testAnUpdateThatReplacedTheBundleGetsThePickBack() throws {
    let writer = writer()
    _ = sync(writer, "plum")
    try FileManager.default.removeItem(atPath: iconFile)
    XCTAssertEqual(writer.state(shown: "plum"), "missing")
    XCTAssertTrue(sync(writer, "plum") == (.write, true))
    XCTAssertEqual(writer.state(shown: "plum"), "picked")
  }

  func testDefaultAfterTheBundleWasReplacedOnlyForgetsTheStamp() throws {
    let writer = writer()
    _ = sync(writer, "plum")
    try FileManager.default.removeItem(atPath: iconFile)
    XCTAssertTrue(sync(writer, "default") == (.forget, true))
    XCTAssertNil(BundleIcon.stamp(for: bundle, in: defaults))
    XCTAssertEqual(calls, ["write"])
  }

  func testAFinderIconTheUserSetIsLeftAloneOnDefault() {
    FileManager.default.createFile(atPath: iconFile, contents: Data())
    XCTAssertTrue(sync(writer(), "default") == (.keep, true))
    XCTAssertTrue(FileManager.default.fileExists(atPath: iconFile))
    XCTAssertEqual(calls, [])
  }

  func testAFailedWriteKeepsTheOldStampSoDefaultStillClearsIt() {
    let writer = writer()
    _ = sync(writer, "plum")
    failing = true
    XCTAssertTrue(sync(writer, "mono") == (.write, false))
    XCTAssertEqual(BundleIcon.stamp(for: bundle, in: defaults), "plum")
    XCTAssertEqual(writer.state(shown: "mono"), "missing")
    XCTAssertTrue(sync(writer, "default") == (.clear, false))
    XCTAssertEqual(BundleIcon.stamp(for: bundle, in: defaults), "plum")
    failing = false
    XCTAssertTrue(sync(writer, "default") == (.clear, true))
    XCTAssertNil(BundleIcon.stamp(for: bundle, in: defaults))
  }

  func testStampsAreKeptPerBundlePath() {
    BundleIcon.setStamp("noir", for: "/Elsewhere/Ardia.app", in: defaults)
    _ = sync(writer(), "plum")
    XCTAssertEqual(BundleIcon.stamp(for: "/Elsewhere/Ardia.app", in: defaults), "noir")
    XCTAssertEqual(BundleIcon.stamp(for: bundle, in: defaults), "plum")
  }

  func testOnlyTheLatestOfQuickPicksIsWritten() {
    let gate = DispatchSemaphore(value: 0)
    let entered = DispatchSemaphore(value: 0)
    var order: [String] = []
    let writer = BundleIconWriter(path: bundle, defaults: defaults) { image, _ in
      entered.signal()
      gate.wait()
      order.append(image == nil ? "clear" : "write")
      return true
    }
    let last = expectation(description: "last pick")
    let image = NSImage(size: NSSize(width: 16, height: 16))
    writer.sync(shown: "plum", image: image)
    XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
    writer.sync(shown: "mono", image: image) { _, _ in XCTFail("a superseded pick ran") }
    writer.sync(shown: "noir", image: image) { _, _ in last.fulfill() }
    gate.signal()
    gate.signal()
    wait(for: [last], timeout: 5)
    XCTAssertEqual(order, ["write", "write"])
    XCTAssertEqual(BundleIcon.stamp(for: bundle, in: defaults), "noir")
  }
}
