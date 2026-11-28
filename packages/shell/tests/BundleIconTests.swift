import AppKit
import XCTest
@testable import ArdiaUpdaterCore

final class BundleIconTests: XCTestCase {
  private var root: String!
  private var bundle: String!
  private var suite: String!
  private var defaults: UserDefaults!
  private var calls: [String] = []
  private var failing = false
  private var readOnly = false

  override func setUpWithError() throws {
    root = NSTemporaryDirectory() + "BundleIconTests-\(UUID().uuidString)"
    bundle = root + "/Ardia.app"
    try FileManager.default.createDirectory(atPath: bundle, withIntermediateDirectories: true)
    suite = "com.ardia.bundle-icon-test-\(UUID().uuidString)"
    defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    calls = []
    failing = false
    readOnly = false
  }

  override func tearDownWithError() throws {
    defaults.removePersistentDomain(forName: suite)
    try? FileManager.default.removeItem(atPath: root)
  }

  private func iconFile(_ bundle: String) -> String { (bundle as NSString).appendingPathComponent(BundleIcon.customIconFile) }

  private func putCustomIcon(on bundle: String, _ contents: String = UUID().uuidString) throws {
    FileManager.default.createFile(atPath: iconFile(bundle), contents: Data())
    try Data(contents.utf8).write(to: URL(fileURLWithPath: iconFile(bundle) + "/..namedfork/rsrc"))
  }

  private func writer(_ path: String? = nil) -> BundleIconWriter {
    BundleIconWriter(
      path: path ?? bundle, defaults: defaults,
      setIcon: { [unowned self] image, path in
        calls.append(image == nil ? "clear" : "write")
        if failing { return false }
        if image == nil {
          try? FileManager.default.removeItem(atPath: iconFile(path))
        } else {
          try? putCustomIcon(on: path)
        }
        return true
      },
      writable: { [unowned self] _ in !readOnly })
  }

  private func state(_ writer: BundleIconWriter, _ shown: String) -> String {
    let answered = expectation(description: "state \(shown)")
    var result = ""
    writer.state(shown: shown) {
      result = $0
      answered.fulfill()
    }
    wait(for: [answered], timeout: 5)
    return result
  }

  private func sync(_ writer: BundleIconWriter, _ shown: String, chosen: Bool = true) -> (BundleIcon.Step, Bool) {
    let finished = expectation(description: "sync \(shown)")
    var result: (BundleIcon.Step, Bool) = (.keep, false)
    writer.sync(shown: shown, image: { shown == "default" ? nil : NSImage(size: NSSize(width: 16, height: 16)) }, picked: chosen ? shown : nil) {
      result = ($0, $1)
      finished.fulfill()
    }
    wait(for: [finished], timeout: 5)
    return result
  }

  func testStepsCoverEveryStateOfTheBundle() {
    let cases: [(String, BundleIcon.Disk, Bool, BundleIcon.Step)] = [
      ("plum", .none, false, .write),
      ("plum", .ours("plum"), false, .keep),
      ("plum", .ours("mono"), false, .write),
      ("plum", .foreign, false, .keep),
      ("plum", .foreign, true, .write),
      ("default", .none, true, .keep),
      ("default", .ours("plum"), false, .clear),
      ("default", .foreign, false, .keep),
      ("default", .foreign, true, .keep),
    ]
    for (shown, disk, chosen, step) in cases {
      XCTAssertEqual(BundleIcon.step(shown: shown, disk: disk, chosen: chosen), step, "\(shown) on \(disk) chosen \(chosen)")
    }
  }

  func testAPickIsWrittenOnceThenKeptAndDefaultRemovesIt() {
    let writer = writer()
    XCTAssertEqual(state(writer, "plum"), "missing")
    XCTAssertTrue(sync(writer, "plum") == (.write, true))
    XCTAssertEqual(state(writer, "plum"), "picked")
    XCTAssertTrue(sync(writer, "plum", chosen: false) == (.keep, true))
    XCTAssertTrue(sync(writer, "mono") == (.write, true))
    XCTAssertTrue(sync(writer, "default", chosen: false) == (.clear, true))
    XCTAssertFalse(FileManager.default.fileExists(atPath: iconFile(bundle)))
    XCTAssertEqual(state(writer, "default"), "default")
    XCTAssertEqual(calls, ["write", "write", "clear"])
  }

  func testAnUpdateThatReplacedTheBundleGetsThePickBackOnLaunch() throws {
    let writer = writer()
    _ = sync(writer, "plum")
    try FileManager.default.removeItem(atPath: iconFile(bundle))
    XCTAssertEqual(state(writer, "plum"), "missing")
    XCTAssertTrue(sync(writer, "plum", chosen: false) == (.write, true))
    XCTAssertEqual(state(writer, "plum"), "picked")
  }

  func testAFinderIconSetAfterArdiasIsTheUsersAndOnlyAnExplicitPickReplacesIt() throws {
    let writer = writer()
    _ = sync(writer, "plum")
    try putCustomIcon(on: bundle, "the user's own icon")
    XCTAssertEqual(state(writer, "plum"), "other")
    XCTAssertTrue(sync(writer, "plum", chosen: false) == (.keep, true))
    XCTAssertTrue(sync(writer, "default", chosen: false) == (.keep, true))
    XCTAssertTrue(sync(writer, "default", chosen: true) == (.keep, true))
    XCTAssertTrue(FileManager.default.fileExists(atPath: iconFile(bundle)))
    XCTAssertEqual(state(writer, "default"), "other")
    XCTAssertTrue(sync(writer, "mono", chosen: true) == (.write, true))
    XCTAssertEqual(state(writer, "mono"), "picked")
    XCTAssertEqual(calls, ["write", "write"])
  }

  func testAMovedAppStillKnowsItsOwnIcon() throws {
    _ = sync(writer(), "plum")
    let moved = root + "/Moved/Ardia.app"
    try FileManager.default.createDirectory(atPath: (moved as NSString).deletingLastPathComponent, withIntermediateDirectories: true)
    try FileManager.default.moveItem(atPath: bundle, toPath: moved)
    let movedWriter = writer(moved)
    XCTAssertEqual(state(movedWriter, "plum"), "picked")
    XCTAssertTrue(sync(movedWriter, "default", chosen: false) == (.clear, true))
    XCTAssertFalse(FileManager.default.fileExists(atPath: iconFile(moved)))
  }

  func testFailuresKeepTheIconOursAndReportItMissing() {
    let writer = writer()
    _ = sync(writer, "plum")
    failing = true
    XCTAssertTrue(sync(writer, "mono") == (.write, false))
    XCTAssertEqual(state(writer, "mono"), "missing")
    XCTAssertTrue(sync(writer, "default") == (.clear, false))
    XCTAssertEqual(state(writer, "default"), "missing")
    failing = false
    XCTAssertTrue(sync(writer, "default", chosen: false) == (.clear, true))
    XCTAssertEqual(state(writer, "default"), "default")
  }

  func testAReadOnlyInstallIsNeverWrittenAndReportsMissing() {
    let writer = writer()
    _ = sync(writer, "plum")
    readOnly = true
    XCTAssertTrue(sync(writer, "mono") == (.write, false))
    XCTAssertTrue(sync(writer, "default") == (.clear, false))
    XCTAssertEqual(state(writer, "default"), "missing")
    XCTAssertEqual(calls, ["write"])
  }

  func testTheStateIsAnsweredAfterPendingWrites() {
    let writer = writer()
    writer.sync(shown: "plum", image: { NSImage(size: NSSize(width: 16, height: 16)) }, picked: "plum")
    XCTAssertEqual(state(writer, "plum"), "picked")
  }

  func testOnlyTheLatestOfQuickPicksIsWritten() {
    let gate = DispatchSemaphore(value: 0)
    let entered = DispatchSemaphore(value: 0)
    var order: [String] = []
    let writer = BundleIconWriter(path: bundle, defaults: defaults, setIcon: { [unowned self] image, path in
      entered.signal()
      gate.wait()
      order.append(image == nil ? "clear" : "write")
      try? putCustomIcon(on: path)
      return true
    })
    let last = expectation(description: "last pick")
    let image = NSImage(size: NSSize(width: 16, height: 16))
    writer.sync(shown: "plum", image: { image }, picked: "plum")
    XCTAssertEqual(entered.wait(timeout: .now() + 5), .success)
    writer.sync(shown: "mono", image: { image }, picked: "mono") { _, _ in XCTFail("a superseded pick ran") }
    writer.sync(shown: "noir", image: { image }, picked: "noir") { _, _ in last.fulfill() }
    gate.signal()
    gate.signal()
    wait(for: [last], timeout: 5)
    XCTAssertEqual(order, ["write", "write"])
    XCTAssertEqual(state(writer, "noir"), "picked")
  }

  func testAnExplicitPickKeepsItsAuthorityWhenAPassiveSyncSupersedesIt() throws {
    try putCustomIcon(on: bundle, "the user's own icon")
    let gate = DispatchSemaphore(value: 0)
    let writer = writer()
    let held = expectation(description: "queue held")
    writer.sync(shown: "default", image: { nil }) { _, _ in
      held.fulfill()
      gate.wait()
    }
    wait(for: [held], timeout: 5)
    writer.sync(shown: "mono", image: { NSImage(size: NSSize(width: 16, height: 16)) }, picked: "mono")
    let survivor = expectation(description: "survivor")
    var step: BundleIcon.Step?
    writer.sync(shown: "mono", image: { NSImage(size: NSSize(width: 16, height: 16)) }) { done, _ in
      step = done
      survivor.fulfill()
    }
    gate.signal()
    wait(for: [survivor], timeout: 5)
    XCTAssertEqual(step, .write)
    XCTAssertEqual(state(writer, "mono"), "picked")
  }

  func testAPickThatCouldntBeWrittenStillReplacesTheUsersIconOnceItCanBe() throws {
    try putCustomIcon(on: bundle, "the user's own icon")
    let underTintedStyle = writer()
    let finished = expectation(description: "pick under Tinted")
    underTintedStyle.sync(shown: "default", image: { nil }, picked: "plum") { _, _ in finished.fulfill() }
    wait(for: [finished], timeout: 5)
    XCTAssertTrue(sync(writer(), "plum", chosen: false) == (.write, true))
    XCTAssertEqual(state(writer(), "plum"), "picked")
    try putCustomIcon(on: bundle, "an icon the user set after the pick landed")
    failing = true
    XCTAssertTrue(sync(writer(), "mono") == (.write, false))
    failing = false
    XCTAssertTrue(sync(writer(), "mono", chosen: false) == (.write, true))
    XCTAssertTrue(sync(writer(), "default") == (.clear, true))
    try putCustomIcon(on: bundle, "an icon the user set after the pick landed")
    XCTAssertTrue(sync(writer(), "mono", chosen: false) == (.keep, true))
    XCTAssertNil(defaults.string(forKey: BundleIcon.chosenKey))
  }

  func testTheWrittenListStaysBoundedAndKeepsTheNewestWrites() {
    for n in 0..<(BundleIcon.writtenLimit * 2) { BundleIcon.remember("fingerprint-\(n)", as: "plum", in: defaults) }
    let written = BundleIcon.written(in: defaults)
    XCTAssertEqual(written.count, BundleIcon.writtenLimit)
    XCTAssertNil(written["fingerprint-0"])
    for n in BundleIcon.writtenLimit..<(BundleIcon.writtenLimit * 2) { XCTAssertEqual(written["fingerprint-\(n)"], "plum") }
  }

  func testTheInstallsOwnIconSurvivesManyWritesElsewhere() {
    let writer = writer()
    _ = sync(writer, "plum")
    for n in 0..<(BundleIcon.writtenLimit - 1) { BundleIcon.remember("another copy's write \(n)", as: "mono", in: defaults) }
    XCTAssertEqual(state(writer, "plum"), "picked")
    XCTAssertTrue(sync(writer, "default", chosen: false) == (.clear, true))
  }

  func testAnIconFileWithoutItsResourceForkIsNoIcon() {
    FileManager.default.createFile(atPath: iconFile(bundle), contents: Data())
    let writer = writer()
    XCTAssertEqual(state(writer, "plum"), "missing")
    XCTAssertTrue(sync(writer, "plum", chosen: false) == (.write, true))
    XCTAssertEqual(state(writer, "plum"), "picked")
  }
}
