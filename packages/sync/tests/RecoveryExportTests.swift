import AppKit
import Darwin
import Foundation
import XCTest
@testable import ArdiaSyncCore

final class TemporaryRecoveryKitTests: XCTestCase {
  private var root: URL!

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent("ardia-kit-tests-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: root)
  }

  private func mode(_ path: String) -> mode_t {
    var info = stat()
    XCTAssertEqual(lstat(path, &info), 0)
    return info.st_mode & 0o777
  }

  func testEachKitGetsItsOwnPrivateFolderAndPrivateFile() throws {
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    let first = try kits.write(Data("one".utf8), named: RecoveryKit.pdfName)
    let second = try kits.write(Data("two".utf8), named: RecoveryKit.pdfName)
    XCTAssertNotEqual(first.deletingLastPathComponent(), second.deletingLastPathComponent())
    for kit in [first, second] {
      let folder = kit.deletingLastPathComponent()
      XCTAssertTrue(folder.lastPathComponent.hasPrefix("\(TemporaryRecoveryKits.prefix)\(getpid())-"))
      XCTAssertEqual(mode(folder.path), 0o700)
      XCTAssertEqual(mode(kit.path), 0o600)
    }
    XCTAssertEqual(try Data(contentsOf: first), Data("one".utf8))
    XCTAssertEqual(kits.liveCount, 2)
    kits.removeAll()
    XCTAssertFalse(FileManager.default.fileExists(atPath: first.deletingLastPathComponent().path))
    XCTAssertFalse(FileManager.default.fileExists(atPath: second.deletingLastPathComponent().path))
  }

  func testAKitIsRemovedWhenItsLifetimeEnds() throws {
    let kits = TemporaryRecoveryKits(root: root, lifetime: 0.2)
    let kit = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    let gone = expectation(description: "removed")
    DispatchQueue.global().asyncAfter(deadline: .now() + 1) {
      if !FileManager.default.fileExists(atPath: kit.deletingLastPathComponent().path) { gone.fulfill() }
    }
    wait(for: [gone], timeout: 5)
    XCTAssertEqual(kits.liveCount, 0)
  }

  func testUnsafeNamesAreRefused() {
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    for name in ["", ".", "..", "a/b", "../escape.pdf"] { XCTAssertThrowsError(try kits.write(Data(), named: name), name) }
    XCTAssertEqual(kits.liveCount, 0)
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: root.path), [])
  }

  func testRemovingOneKitLeavesTheOthers() throws {
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    let kept = try kits.write(Data("kept".utf8), named: "a.pdf")
    let dropped = try kits.write(Data("dropped".utf8), named: "b.pdf")
    kits.remove(containing: dropped)
    XCTAssertTrue(FileManager.default.fileExists(atPath: kept.path))
    XCTAssertFalse(FileManager.default.fileExists(atPath: dropped.deletingLastPathComponent().path))
    kits.removeAll()
  }

  func testOrphanCleanupKeepsAnotherLiveInstancesFreshKitAndRemovesTheRest() throws {
    let fileManager = FileManager.default
    func folder(_ name: String, age: TimeInterval) throws -> String {
      let path = root.appendingPathComponent(name, isDirectory: true).path
      try fileManager.createDirectory(atPath: path, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
      try Data("kit".utf8).write(to: URL(fileURLWithPath: path).appendingPathComponent(RecoveryKit.pdfName))
      try fileManager.setAttributes([.modificationDate: Date(timeIntervalSinceNow: -age)], ofItemAtPath: path)
      return path
    }
    let alive: pid_t = 4242
    let dead: pid_t = 4343
    let own: pid_t = 4141
    let liveFresh = try folder("\(TemporaryRecoveryKits.prefix)\(alive)-AAAAAA", age: 10)
    let liveStale = try folder("\(TemporaryRecoveryKits.prefix)\(alive)-BBBBBB", age: 600)
    let deadFresh = try folder("\(TemporaryRecoveryKits.prefix)\(dead)-CCCCCC", age: 10)
    let ownFresh = try folder("\(TemporaryRecoveryKits.prefix)\(own)-DDDDDD", age: 10)
    let unparsable = try folder("\(TemporaryRecoveryKits.prefix)nopid", age: 10)
    let legacy = try folder(TemporaryRecoveryKits.legacyFolderName, age: 10)
    let unrelated = try folder("someone-else-XXXXXX", age: 6000)
    let target = try folder("symlink-target", age: 6000)
    let link = root.appendingPathComponent("\(TemporaryRecoveryKits.prefix)\(dead)-LINKED").path
    XCTAssertEqual(symlink(target, link), 0)
    let removed = TemporaryRecoveryKits.removeOrphans(in: root, olderThan: 300, now: Date(), ownPid: own, isAlive: { $0 == alive })
    XCTAssertEqual(Set(removed), Set([liveStale, deadFresh, unparsable, legacy]))
    for path in [liveFresh, ownFresh, unrelated, target] { XCTAssertTrue(fileManager.fileExists(atPath: path), path) }
    XCTAssertTrue(fileManager.fileExists(atPath: URL(fileURLWithPath: target).appendingPathComponent(RecoveryKit.pdfName).path), "a link is never followed")
    var info = stat()
    XCTAssertEqual(lstat(link, &info), 0, "a link with the prefix is left alone")
  }

  func testThisProcessIsAliveAndAnUnusedPidIsNot() {
    XCTAssertTrue(TemporaryRecoveryKits.processIsAlive(getpid()))
    XCTAssertFalse(TemporaryRecoveryKits.processIsAlive(0))
    XCTAssertEqual(TemporaryRecoveryKits.pidOf("\(TemporaryRecoveryKits.prefix)123-abcdef"), 123)
    XCTAssertNil(TemporaryRecoveryKits.pidOf("\(TemporaryRecoveryKits.prefix)abc-abcdef"))
    XCTAssertNil(TemporaryRecoveryKits.pidOf("other-123-abcdef"))
  }
}

final class ConcealedClipboardTests: XCTestCase {
  private var pasteboard: NSPasteboard!

  override func setUp() {
    pasteboard = NSPasteboard(name: NSPasteboard.Name("ardia.sync.tests.\(UUID().uuidString)"))
  }

  override func tearDown() {
    pasteboard.releaseGlobally()
  }

  private func settle(_ seconds: TimeInterval) {
    RunLoop.main.run(until: Date(timeIntervalSinceNow: seconds))
  }

  func testThePhraseIsMarkedConcealedAndTransientOnTheSameItem() throws {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 60)
    XCTAssertTrue(clipboard.write(string: "abandon art"))
    let items = try XCTUnwrap(pasteboard.pasteboardItems)
    XCTAssertEqual(items.count, 1)
    let types = Set(items[0].types)
    XCTAssertTrue(types.isSuperset(of: [.string, ConcealedClipboard.concealedType, ConcealedClipboard.transientType]))
    XCTAssertEqual(items[0].string(forType: .string), "abandon art")
    XCTAssertTrue(clipboard.holdsOurCopy)
  }

  func testAKitFileIsMarkedOnTheSameItemAsItsURL() throws {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 60)
    let url = URL(fileURLWithPath: "/tmp/ardia-recovery-kit-1-AAAAAA/Ardia Recovery Kit.pdf")
    XCTAssertTrue(clipboard.write(fileURL: url))
    let items = try XCTUnwrap(pasteboard.pasteboardItems)
    XCTAssertEqual(items.count, 1)
    XCTAssertEqual(items[0].string(forType: .fileURL), url.absoluteString)
    XCTAssertTrue(Set(items[0].types).isSuperset(of: [ConcealedClipboard.concealedType, ConcealedClipboard.transientType]))
    XCTAssertFalse(clipboard.write(fileURL: URL(string: "https://example.com/kit.pdf")!))
  }

  func testOurCopyExpires() {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 0.1)
    XCTAssertTrue(clipboard.write(string: "abandon art"))
    settle(0.5)
    XCTAssertNil(pasteboard.string(forType: .string))
    XCTAssertFalse(clipboard.holdsOurCopy)
  }

  func testExpiryNeverClearsANewerCopy() {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 0.1)
    XCTAssertTrue(clipboard.write(string: "abandon art"))
    pasteboard.clearContents()
    pasteboard.setString("the user's own copy", forType: .string)
    settle(0.5)
    XCTAssertEqual(pasteboard.string(forType: .string), "the user's own copy")
    clipboard.expireNow()
    XCTAssertEqual(pasteboard.string(forType: .string), "the user's own copy")
  }

  func testExpiringNowClearsOnlyOurCopy() {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 60)
    XCTAssertTrue(clipboard.write(string: "abandon art"))
    clipboard.expireNow()
    XCTAssertNil(pasteboard.string(forType: .string))
  }

  func testASecondCopyRestartsTheLifetime() {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 0.4)
    XCTAssertTrue(clipboard.write(string: "first"))
    settle(0.25)
    XCTAssertTrue(clipboard.write(string: "second"))
    settle(0.25)
    XCTAssertEqual(pasteboard.string(forType: .string), "second")
    settle(0.4)
    XCTAssertNil(pasteboard.string(forType: .string))
  }
}
