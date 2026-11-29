import Darwin
import Security
import XCTest
@testable import ArdiaUpdaterCore

final class PrivateBundleCopyTests: XCTestCase {
  var scratch: URL!
  var parent: URL!

  override func setUpWithError() throws {
    let temporary = try XCTUnwrap(PrivateBundleCopy.realFolder(FileManager.default.temporaryDirectory))
    scratch = temporary.appendingPathComponent("private-copy-\(UUID().uuidString)", isDirectory: true)
    parent = scratch.appendingPathComponent("private", isDirectory: true)
    try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    chmod(parent.path, 0o755)
    PrivateBundleCopy.remove(scratch)
  }

  func signedApp(_ name: String = "Ardia", executable: String = "Ardia", identifier: String = "dev.ardia.prewarmtest", build: String = "4242",
                 in staging: URL? = nil) throws -> URL {
    let app = (staging ?? scratch.appendingPathComponent("staged/\(UUID().uuidString)", isDirectory: true)).appendingPathComponent("\(name).app", isDirectory: true)
    let contents = app.appendingPathComponent("Contents")
    try FileManager.default.createDirectory(at: contents.appendingPathComponent("MacOS"), withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: contents.appendingPathComponent("Resources"), withIntermediateDirectories: true)
    let info: [String: Any] = ["CFBundleExecutable": executable, "CFBundleIdentifier": identifier, "CFBundlePackageType": "APPL", "CFBundleVersion": build]
    try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: contents.appendingPathComponent("Info.plist"))
    try Data("sealed".utf8).write(to: contents.appendingPathComponent("Resources/strings.txt"))
    if !executable.contains("/") {
      try FileManager.default.copyItem(atPath: "/usr/bin/true", toPath: contents.appendingPathComponent("MacOS/\(executable)").path)
      try codesign(app)
    }
    return app
  }

  func codesign(_ app: URL, identifier: String? = nil) throws {
    let tool = Process()
    tool.executableURL = URL(fileURLWithPath: "/usr/bin/codesign")
    tool.arguments = ["--force", "--sign", "-"] + (identifier.map { ["--identifier", $0] } ?? []) + [app.path]
    tool.standardOutput = FileHandle.nullDevice
    tool.standardError = FileHandle.nullDevice
    try tool.run()
    tool.waitUntilExit()
    XCTAssertEqual(tool.terminationStatus, 0)
  }

  func requirement(of app: URL) throws -> SecRequirement {
    var code: SecStaticCode?
    var requirement: SecRequirement?
    XCTAssertEqual(SecStaticCodeCreateWithPath(app as CFURL, [], &code), errSecSuccess)
    XCTAssertEqual(SecCodeCopyDesignatedRequirement(try XCTUnwrap(code), [], &requirement), errSecSuccess)
    return try XCTUnwrap(requirement)
  }

  func leftovers() throws -> [String] {
    try FileManager.default.contentsOfDirectory(atPath: parent.path)
  }

  func testTheCopyLivesInAFolderOnlyThisUserCanOpen() throws {
    let app = try signedApp()
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    var info = stat()
    XCTAssertEqual(lstat(copy.folder.path, &info), 0)
    XCTAssertEqual(info.st_mode & 0o777, 0o700)
    XCTAssertEqual(info.st_uid, geteuid())
    XCTAssertEqual(copy.folder.deletingLastPathComponent().standardizedFileURL.path, parent.standardizedFileURL.path)
    XCTAssertEqual(copy.bundle.lastPathComponent, "Ardia.app")
    XCTAssertEqual(copy.executable.path, copy.bundle.appendingPathComponent("Contents/MacOS/Ardia").path)
    XCTAssertTrue(PrivateBundleCopy.isPrivate(copy.folder))
  }

  func testTheCopyIsVerifiedAgainstTheRequirement() throws {
    let app = try signedApp()
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    XCTAssertTrue(copy.satisfies(try requirement(of: app)))
    let stranger = try signedApp(identifier: "dev.ardia.someoneelse")
    XCTAssertFalse(copy.satisfies(try requirement(of: stranger)))
  }

  func testATamperedCopyFailsVerification() throws {
    let app = try signedApp()
    let wanted = try requirement(of: app)
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    try Data("swapped".utf8).write(to: copy.bundle.appendingPathComponent("Contents/Resources/strings.txt"))
    XCTAssertFalse(copy.satisfies(wanted))
  }

  func testChangingTheStagedBundleAfterCopyingLeavesTheVerifiedCopyAlone() throws {
    let app = try signedApp()
    let wanted = try requirement(of: app)
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    XCTAssertTrue(copy.satisfies(wanted))
    let verified = try Data(contentsOf: copy.executable)
    try FileManager.default.removeItem(at: app.appendingPathComponent("Contents/MacOS/Ardia"))
    try FileManager.default.copyItem(atPath: "/bin/sh", toPath: app.appendingPathComponent("Contents/MacOS/Ardia").path)
    try Data("swapped".utf8).write(to: app.appendingPathComponent("Contents/Resources/strings.txt"))
    XCTAssertTrue(copy.satisfies(wanted))
    XCTAssertEqual(try Data(contentsOf: copy.executable), verified)
  }

  func testAStagedSymlinkIsNotFollowed() throws {
    let app = try signedApp()
    let link = scratch.appendingPathComponent("Link.app")
    try FileManager.default.createSymbolicLink(at: link, withDestinationURL: app)
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: link, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .notABundle)
    }
    XCTAssertEqual(try leftovers(), [])
  }

  func testAnExecutableOutsideTheBundleIsRefused() throws {
    let escaping = try signedApp(executable: "../../../outside")
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: escaping, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .noExecutable)
    }
    let app = try signedApp()
    let main = app.appendingPathComponent("Contents/MacOS/Ardia")
    try FileManager.default.removeItem(at: main)
    try FileManager.default.createSymbolicLink(at: main, withDestinationURL: URL(fileURLWithPath: "/usr/bin/true"))
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: app, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .noExecutable)
    }
    XCTAssertEqual(try leftovers(), [])
  }

  func testAMissingStagedBundleLeavesNoFolderBehind() throws {
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: scratch.appendingPathComponent("Gone.app"), in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .clone(ENOENT))
    }
    XCTAssertEqual(try leftovers(), [])
  }

  func testAnUnwritableParentFailsBeforeCopying() throws {
    chmod(parent.path, 0o500)
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: try signedApp(), in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .folder(EACCES))
    }
  }

  func testRemoveDeletesTheCopyEvenWithReadOnlyFolders() throws {
    let copy = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    chmod(copy.bundle.appendingPathComponent("Contents/Resources").path, 0o500)
    chmod(copy.bundle.appendingPathComponent("Contents").path, 0o500)
    copy.remove()
    XCTAssertFalse(FileManager.default.fileExists(atPath: copy.folder.path))
    XCTAssertEqual(try leftovers(), [])
  }

  func identifierRequirement() throws -> SecRequirement {
    var requirement: SecRequirement?
    XCTAssertEqual(SecRequirementCreateWithString("identifier \"dev.ardia.prewarmtest\"" as CFString, [], &requirement), errSecSuccess)
    return try XCTUnwrap(requirement)
  }

  func launch(_ copy: PrivateBundleCopy, admitting requirement: SecRequirement) throws -> DisclaimedSpawn.Ending? {
    let verified = try XCTUnwrap(copy.verifiedCdhashes(requirement))
    let pid = try DisclaimedSpawn.spawn(copy.executable, environment: [:], admit: { copy.admits($0, requirement, expecting: verified) })
    let ending = DisclaimedSpawn.waitForExit(pid)
    DisclaimedSpawn.reap(pid)
    return ending
  }

  func testTheLaunchedCopyIsAdmittedFromItsLiveSignature() throws {
    let app = try signedApp()
    let wanted = try requirement(of: app)
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    XCTAssertTrue(copy.satisfies(wanted))
    XCTAssertEqual(try launch(copy, admitting: wanted), .exited(0))
  }

  func testAnExecutableSwappedAfterVerificationIsRefusedBeforeItRuns() throws {
    let app = try signedApp()
    let wanted = try requirement(of: app)
    let copy = try PrivateBundleCopy.make(of: app, in: parent)
    let verified = try XCTUnwrap(copy.verifiedCdhashes(wanted))
    let swapped = scratch.appendingPathComponent("swapped")
    try FileManager.default.copyItem(atPath: "/usr/bin/false", toPath: swapped.path)
    try codesign(swapped, identifier: "dev.ardia.prewarmtest")
    try FileManager.default.removeItem(at: copy.executable)
    try FileManager.default.copyItem(at: swapped, to: copy.executable)
    XCTAssertThrowsError(try DisclaimedSpawn.spawn(copy.executable, environment: [:], admit: { copy.admits($0, wanted, expecting: verified) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
  }

  func resignedWithAnotherExecutable(_ copy: PrivateBundleCopy) throws {
    try FileManager.default.removeItem(at: copy.executable)
    try FileManager.default.copyItem(atPath: "/usr/bin/false", toPath: copy.executable.path)
    try codesign(copy.bundle)
  }

  func testAnotherValidlySignedBuildSwappedInBeforeLaunchIsRefused() throws {
    let wanted = try identifierRequirement()
    let copy = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    let verified = try XCTUnwrap(copy.verifiedCdhashes(wanted))
    try resignedWithAnotherExecutable(copy)
    let swapped = try XCTUnwrap(copy.verifiedCdhashes(wanted))
    XCTAssertNotEqual(swapped, verified)
    XCTAssertThrowsError(try DisclaimedSpawn.spawn(copy.executable, environment: [:], admit: { copy.admits($0, wanted, expecting: verified) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
  }

  func testAnotherValidlySignedBuildSwappedInWhileSuspendedIsRefused() throws {
    let wanted = try identifierRequirement()
    let copy = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    let verified = try XCTUnwrap(copy.verifiedCdhashes(wanted))
    var liveSignatureMatched = false
    XCTAssertThrowsError(try DisclaimedSpawn.spawn(copy.executable, environment: [:], admit: { pid in
      liveSignatureMatched = PrivateBundleCopy.admits(pid, wanted, expecting: verified, launchedFrom: [copy.bundle, copy.executable], recheck: copy.bundle, executable: copy.executable)
      try? self.resignedWithAnotherExecutable(copy)
      return copy.admits(pid, wanted, expecting: verified)
    })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
    XCTAssertTrue(liveSignatureMatched)
  }

  func testASealedResourceEditedAfterVerificationIsRefusedBeforeItRuns() throws {
    let wanted = try identifierRequirement()
    let copy = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    let verified = try XCTUnwrap(copy.verifiedCdhashes(wanted))
    try Data("swapped".utf8).write(to: copy.bundle.appendingPathComponent("Contents/Resources/strings.txt"))
    XCTAssertThrowsError(try DisclaimedSpawn.spawn(copy.executable, environment: [:], admit: { copy.admits($0, wanted, expecting: verified) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
    let fresh = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    let freshVerified = try XCTUnwrap(fresh.verifiedCdhashes(wanted))
    XCTAssertThrowsError(try DisclaimedSpawn.spawn(fresh.executable, environment: [:], admit: { pid in
      try? Data("edited".utf8).write(to: fresh.bundle.appendingPathComponent("Contents/Resources/strings.txt"))
      return fresh.admits(pid, wanted, expecting: freshVerified)
    })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
  }

  func testTheUntouchedCopyIsAdmittedUnderTheSameLooseRequirement() throws {
    let copy = try PrivateBundleCopy.make(of: try signedApp(), in: parent)
    XCTAssertEqual(try launch(copy, admitting: try identifierRequirement()), .exited(0))
  }

  func testTheCopyReportsTheBuildItWasVerifiedAs() throws {
    let copy = try PrivateBundleCopy.make(of: try signedApp(build: "1234"), in: parent)
    XCTAssertEqual(copy.version, "1234")
  }

  func testASymlinkedContentsFolderIsNeverRead() throws {
    let app = try signedApp()
    let elsewhere = try signedApp(executable: "Other")
    let contents = app.appendingPathComponent("Contents")
    try FileManager.default.removeItem(at: contents)
    try FileManager.default.createSymbolicLink(at: contents, withDestinationURL: elsewhere.appendingPathComponent("Contents"))
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: app, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .noExecutable)
    }
    XCTAssertEqual(try leftovers(), [])
  }

  func testASymlinkedInfoPlistOrMacOSFolderIsRefused() throws {
    let app = try signedApp()
    let plist = app.appendingPathComponent("Contents/Info.plist")
    let real = scratch.appendingPathComponent("Info.plist")
    try FileManager.default.moveItem(at: plist, to: real)
    try FileManager.default.createSymbolicLink(at: plist, withDestinationURL: real)
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: app, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .noExecutable)
    }
    let other = try signedApp()
    let macOS = other.appendingPathComponent("Contents/MacOS")
    let moved = scratch.appendingPathComponent("MacOS")
    try FileManager.default.moveItem(at: macOS, to: moved)
    try FileManager.default.createSymbolicLink(at: macOS, withDestinationURL: moved)
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: other, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .noExecutable)
    }
    XCTAssertEqual(try leftovers(), [])
  }

  func testASymlinkInsideTheStagingPathIsRefusedBeforeCloning() throws {
    let root = scratch.appendingPathComponent("installation", isDirectory: true)
    let real = scratch.appendingPathComponent("real", isDirectory: true)
    try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: real, withIntermediateDirectories: true)
    _ = try signedApp(in: real)
    try FileManager.default.createSymbolicLink(at: root.appendingPathComponent("abc"), withDestinationURL: real)
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: root.appendingPathComponent("abc/Ardia.app"), under: root, in: parent)) { error in
      guard case .staging = error as? PrivateBundleCopy.Failure else { return XCTFail("\(error)") }
    }
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: real.appendingPathComponent("Ardia.app"), under: root, in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .staging(EINVAL))
    }
    let linkedRoot = scratch.appendingPathComponent("linked", isDirectory: true)
    try FileManager.default.createSymbolicLink(at: linkedRoot, withDestinationURL: root)
    let throughLink = try signedApp(in: root.appendingPathComponent("direct", isDirectory: true))
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: linkedRoot.appendingPathComponent("direct/Ardia.app"), under: linkedRoot, in: parent)) { error in
      guard case .staging = error as? PrivateBundleCopy.Failure else { return XCTFail("\(error)") }
    }
    XCTAssertThrowsError(try PrivateBundleCopy.make(of: throughLink, under: URL(fileURLWithPath: "installation/direct", isDirectory: true), in: parent)) { error in
      XCTAssertEqual(error as? PrivateBundleCopy.Failure, .staging(EINVAL))
    }
    XCTAssertTrue(PrivateBundleCopy.isRealFolder(root))
    XCTAssertFalse(PrivateBundleCopy.isRealFolder(linkedRoot))
    XCTAssertFalse(PrivateBundleCopy.isRealFolder(linkedRoot.appendingPathComponent("direct")))
    let nested = root.appendingPathComponent("abc2/inner", isDirectory: true)
    try FileManager.default.createDirectory(at: nested, withIntermediateDirectories: true)
    let staged = try signedApp(in: nested)
    let copy = try PrivateBundleCopy.make(of: staged, under: root, in: parent)
    XCTAssertTrue(copy.satisfies(try requirement(of: staged)))
    copy.remove()
    XCTAssertEqual(try leftovers(), [])
  }

  func testThePrivateFolderNamesItsOwner() throws {
    let folder = try PrivateBundleCopy.privateFolder(in: parent)
    XCTAssertEqual(PrivateBundleCopy.owner(ofFolderNamed: folder.lastPathComponent), getpid())
    XCTAssertNil(PrivateBundleCopy.owner(ofFolderNamed: "ardia-prewarm.AbC123"))
    XCTAssertNil(PrivateBundleCopy.owner(ofFolderNamed: "something-else.12.abc"))
  }

  func testOnlyAbandonedPrewarmFoldersAreSwept() throws {
    let dead: pid_t = 999_991
    let alive: pid_t = 999_992
    let names = ["ardia-prewarm.\(dead).aaaaaa", "ardia-prewarm.\(alive).bbbbbb", "ardia-prewarm.\(getpid()).cccccc",
                 "ardia-prewarm.OLDOLD", "ardia-prewarm.NEWNEW", "unrelated.\(dead).dddddd"]
    for name in names { try FileManager.default.createDirectory(at: parent.appendingPathComponent(name), withIntermediateDirectories: true) }
    let old = Date().addingTimeInterval(-2 * PrivateBundleCopy.abandonedAfter)
    for name in names where name != "ardia-prewarm.NEWNEW" {
      try FileManager.default.setAttributes([.modificationDate: old], ofItemAtPath: parent.appendingPathComponent(name).path)
    }
    FileManager.default.createFile(atPath: parent.appendingPathComponent("ardia-prewarm.\(dead).file").path, contents: Data())
    let swept = PrivateBundleCopy.abandonedFolders(in: parent) { $0 == alive }.map(\.lastPathComponent)
    XCTAssertEqual(swept, ["ardia-prewarm.\(dead).aaaaaa", "ardia-prewarm.OLDOLD"])
  }
}
