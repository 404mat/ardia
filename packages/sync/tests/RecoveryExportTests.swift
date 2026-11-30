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
    for name in ["", ".", "..", "a/b", "../escape.pdf", "kit\0.pdf", String(repeating: "k", count: 256)] { XCTAssertThrowsError(try kits.write(Data(), named: name), name) }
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

  func testOrphanCleanupKeepsLiveKitsAndRemovesOnlyOurOwnShapeOfLeftovers() throws {
    let fileManager = FileManager.default
    func folder(_ name: String, age: TimeInterval, files: [String] = [RecoveryKit.pdfName]) throws -> String {
      let path = root.appendingPathComponent(name, isDirectory: true).path
      try fileManager.createDirectory(atPath: path, withIntermediateDirectories: false, attributes: [.posixPermissions: 0o700])
      for file in files { try Data("kit".utf8).write(to: URL(fileURLWithPath: path).appendingPathComponent(file)) }
      let when = Date(timeIntervalSinceNow: -age)
      try fileManager.setAttributes([.creationDate: when, .modificationDate: when], ofItemAtPath: path)
      return path
    }
    let now = Date()
    let alive: pid_t = 4242
    let reused: pid_t = 4444
    let dead: pid_t = 4343
    let own: pid_t = 4141
    let starts: [pid_t: Date] = [alive: now.addingTimeInterval(-3600), reused: now.addingTimeInterval(-5), own: now.addingTimeInterval(-30)]
    let liveFresh = try folder("\(TemporaryRecoveryKits.prefix)\(alive)-AAAAAA", age: 10)
    let liveStale = try folder("\(TemporaryRecoveryKits.prefix)\(alive)-BBBBBB", age: 600)
    let deadFresh = try folder("\(TemporaryRecoveryKits.prefix)\(dead)-CCCCCC", age: 10)
    let ownFresh = try folder("\(TemporaryRecoveryKits.prefix)\(own)-DDDDDD", age: 10)
    let ownBeforeStart = try folder("\(TemporaryRecoveryKits.prefix)\(own)-EEEEEE", age: 60)
    let reusedPid = try folder("\(TemporaryRecoveryKits.prefix)\(reused)-FFFFFF", age: 60)
    let unparsable = try folder("\(TemporaryRecoveryKits.prefix)nopid", age: 6000)
    let zeroPid = try folder("\(TemporaryRecoveryKits.prefix)0-GGGGGG", age: 6000)
    let wrongShape = try folder("\(TemporaryRecoveryKits.prefix)\(dead)-short", age: 6000)
    let strangeContents = try folder("\(TemporaryRecoveryKits.prefix)\(dead)-HHHHHH", age: 6000, files: ["notes.txt"])
    let legacy = try folder(TemporaryRecoveryKits.legacyFolderName, age: 10)
    let unrelated = try folder("someone-else-XXXXXX", age: 6000)
    let target = try folder("symlink-target", age: 6000)
    let link = root.appendingPathComponent("\(TemporaryRecoveryKits.prefix)\(dead)-LINKED").path
    XCTAssertEqual(symlink(target, link), 0)
    let nested = try folder("\(TemporaryRecoveryKits.prefix)\(dead)-NESTED", age: 6000, files: [])
    XCTAssertEqual(symlink(URL(fileURLWithPath: target).appendingPathComponent(RecoveryKit.pdfName).path, URL(fileURLWithPath: nested).appendingPathComponent(RecoveryKit.pdfName).path), 0)
    let removed = TemporaryRecoveryKits.removeOrphans(in: root, olderThan: 300, now: now, started: { starts[$0] })
    XCTAssertEqual(Set(removed), Set([liveStale, deadFresh, ownBeforeStart, reusedPid, legacy]))
    for path in [liveFresh, ownFresh, unparsable, zeroPid, wrongShape, strangeContents, unrelated, target, nested] { XCTAssertTrue(fileManager.fileExists(atPath: path), path) }
    XCTAssertTrue(fileManager.fileExists(atPath: URL(fileURLWithPath: target).appendingPathComponent(RecoveryKit.pdfName).path), "a link is never followed")
    var info = stat()
    XCTAssertEqual(lstat(link, &info), 0, "a link with the prefix is left alone")
  }

  func testThisProcessIsAliveAndAnUnusedPidIsNot() {
    XCTAssertTrue(TemporaryRecoveryKits.processIsAlive(getpid()))
    XCTAssertFalse(TemporaryRecoveryKits.processIsAlive(0))
    let started = try! XCTUnwrap(TemporaryRecoveryKits.processStart(getpid()))
    XCTAssertLessThanOrEqual(started, Date())
    XCTAssertEqual(TemporaryRecoveryKits.pidOf("\(TemporaryRecoveryKits.prefix)123-abcDE9"), 123)
    for name in ["\(TemporaryRecoveryKits.prefix)abc-abcdef", "other-123-abcdef", "\(TemporaryRecoveryKits.prefix)0-abcdef", "\(TemporaryRecoveryKits.prefix)-1-abcdef",
                 "\(TemporaryRecoveryKits.prefix)012-abcdef", "\(TemporaryRecoveryKits.prefix)123-abc", "\(TemporaryRecoveryKits.prefix)123-abc.ef", "\(TemporaryRecoveryKits.prefix)99999999999-abcdef"] {
      XCTAssertNil(TemporaryRecoveryKits.pidOf(name), name)
    }
  }

  func testASavedKitLandsInTheFolderChosenEvenIfItsPathIsSwappedBeforeTheWrite() throws {
    let chosen = root.appendingPathComponent("chosen", isDirectory: true)
    let elsewhere = root.appendingPathComponent("elsewhere", isDirectory: true)
    try FileManager.default.createDirectory(at: chosen, withIntermediateDirectories: false)
    try FileManager.default.createDirectory(at: elsewhere, withIntermediateDirectories: false)
    let destination = try RecoveryKitDestination(chosen: chosen.appendingPathComponent(RecoveryKit.pdfName))
    let moved = root.appendingPathComponent("moved", isDirectory: true)
    XCTAssertEqual(rename(chosen.path, moved.path), 0)
    XCTAssertEqual(symlink(elsewhere.path, chosen.path), 0)
    let staged = try destination.stage(Data("kit".utf8))
    try destination.commit(staged)
    XCTAssertEqual(try Data(contentsOf: moved.appendingPathComponent(RecoveryKit.pdfName)), Data("kit".utf8))
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: elsewhere.path), [])
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: moved.path), [RecoveryKit.pdfName], "no staging file is left behind")
    XCTAssertEqual(mode(moved.appendingPathComponent(RecoveryKit.pdfName).path), 0o600)
  }

  func testASavedKitReplacesALinkAtTheDestinationInsteadOfWritingThroughIt() throws {
    let folder = root.appendingPathComponent("folder", isDirectory: true)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    let victim = root.appendingPathComponent("victim.txt")
    try Data("keep".utf8).write(to: victim)
    let kit = folder.appendingPathComponent(RecoveryKit.pdfName)
    XCTAssertEqual(symlink(victim.path, kit.path), 0)
    let destination = try RecoveryKitDestination(chosen: kit)
    try destination.commit(try destination.stage(Data("kit".utf8)))
    XCTAssertEqual(try Data(contentsOf: victim), Data("keep".utf8))
    var info = stat()
    XCTAssertEqual(lstat(kit.path, &info), 0)
    XCTAssertEqual(info.st_mode & S_IFMT, S_IFREG)
  }

  func testADiscardedSaveLeavesNothingAndAParentLinkOrUnsafeNameIsRefused() throws {
    let folder = root.appendingPathComponent("folder", isDirectory: true)
    try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: false)
    let destination = try RecoveryKitDestination(chosen: folder.appendingPathComponent(RecoveryKit.textName))
    destination.discard(try destination.stage(Data("kit".utf8)))
    XCTAssertEqual(try FileManager.default.contentsOfDirectory(atPath: folder.path), [])
    let link = root.appendingPathComponent("link", isDirectory: true)
    XCTAssertEqual(symlink(folder.path, link.path), 0)
    XCTAssertThrowsError(try RecoveryKitDestination(chosen: link.appendingPathComponent(RecoveryKit.textName)))
    XCTAssertThrowsError(try RecoveryKitDestination(chosen: URL(string: "https://example.com/kit.txt")!))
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

  func testExpiryStillClearsOurCopyAfterTheClipboardIsReleased() {
    var clipboard: ConcealedClipboard? = ConcealedClipboard(pasteboard: pasteboard, lifetime: 0.1)
    XCTAssertTrue(clipboard?.write(string: "abandon art") ?? false)
    clipboard = nil
    settle(0.5)
    XCTAssertNil(pasteboard.string(forType: .string))
  }

  func testOurCopyIsTheOneThePreparationCounted() {
    let clipboard = ConcealedClipboard(pasteboard: pasteboard, lifetime: 60)
    let before = pasteboard.changeCount
    XCTAssertTrue(clipboard.write(string: "abandon art"))
    XCTAssertGreaterThan(pasteboard.changeCount, before)
    XCTAssertTrue(clipboard.holdsOurCopy)
    pasteboard.clearContents()
    XCTAssertFalse(clipboard.holdsOurCopy)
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

final class RecoveryKitSharesTests: XCTestCase {
  private var root: URL!

  override func setUpWithError() throws {
    root = FileManager.default.temporaryDirectory.appendingPathComponent("ardia-share-tests-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: root)
  }

  private final class Granted: RecoveryGrantAttempt {
    func start(_ done: @escaping (Bool) -> Void) { done(true) }
    func cancel() {}
  }

  private func granted() -> (RecoveryGrant, RecoveryGrant.Epochs) {
    let grant = RecoveryGrant { Granted() }
    var epochs: RecoveryGrant.Epochs?
    grant.confirm { epochs = $0 }
    return (grant, epochs!)
  }

  private let service = NSSharingService(title: "Test", image: NSImage(), alternateImage: nil) {}

  func testAServiceChosenAfterARevocationFindsNoKit() throws {
    let (grant, epochs) = granted()
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    let shares = RecoveryKitShares(grant: grant, kits: kits)
    let kit = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    let picker = shares.picker(sharing: kit, for: epochs)
    XCTAssertEqual(shares.sharingServicePicker(picker, sharingServicesForItems: [kit], proposedSharingServices: [service]).count, 1)
    grant.revoke(.locked)
    XCTAssertTrue(shares.sharingServicePicker(picker, sharingServicesForItems: [kit], proposedSharingServices: [service]).isEmpty, "a revoked share offers no service")
    shares.sharingServicePicker(picker, didChoose: service)
    XCTAssertFalse(FileManager.default.fileExists(atPath: kit.path))
    XCTAssertEqual(shares.openCount, 0)
  }

  func testAServiceChosenWhileGrantedKeepsTheKitAndACancelledShareRemovesIt() throws {
    let (grant, epochs) = granted()
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    let shares = RecoveryKitShares(grant: grant, kits: kits)
    let shared = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    shares.sharingServicePicker(shares.picker(sharing: shared, for: epochs), didChoose: service)
    XCTAssertTrue(FileManager.default.fileExists(atPath: shared.path))
    let cancelled = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    shares.sharingServicePicker(shares.picker(sharing: cancelled, for: epochs), didChoose: nil)
    XCTAssertFalse(FileManager.default.fileExists(atPath: cancelled.path))
    kits.removeAll()
  }

  func testClosingEveryShareRemovesTheirKits() throws {
    let (grant, epochs) = granted()
    let kits = TemporaryRecoveryKits(root: root, lifetime: 60)
    let shares = RecoveryKitShares(grant: grant, kits: kits)
    let first = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    let second = try kits.write(Data("kit".utf8), named: RecoveryKit.pdfName)
    _ = shares.picker(sharing: first, for: epochs)
    _ = shares.picker(sharing: second, for: epochs)
    XCTAssertEqual(shares.openCount, 2)
    shares.closeAll()
    XCTAssertEqual(shares.openCount, 0)
    XCTAssertEqual(kits.liveCount, 0)
    XCTAssertFalse(FileManager.default.fileExists(atPath: first.path))
    XCTAssertFalse(FileManager.default.fileExists(atPath: second.path))
  }
}
