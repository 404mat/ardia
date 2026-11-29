import Darwin
import Security
import XCTest
@testable import ArdiaUpdaterCore

final class PrivateBundleCopyTests: XCTestCase {
  var scratch: URL!
  var parent: URL!

  override func setUpWithError() throws {
    scratch = FileManager.default.temporaryDirectory.appendingPathComponent("private-copy-\(UUID().uuidString)", isDirectory: true)
    parent = scratch.appendingPathComponent("private", isDirectory: true)
    try FileManager.default.createDirectory(at: parent, withIntermediateDirectories: true)
  }

  override func tearDownWithError() throws {
    chmod(parent.path, 0o755)
    PrivateBundleCopy.remove(scratch)
  }

  func signedApp(_ name: String = "Ardia", executable: String = "Ardia", identifier: String = "dev.ardia.prewarmtest") throws -> URL {
    let app = scratch.appendingPathComponent("staged/\(UUID().uuidString)/\(name).app", isDirectory: true)
    let contents = app.appendingPathComponent("Contents")
    try FileManager.default.createDirectory(at: contents.appendingPathComponent("MacOS"), withIntermediateDirectories: true)
    try FileManager.default.createDirectory(at: contents.appendingPathComponent("Resources"), withIntermediateDirectories: true)
    let info: [String: Any] = ["CFBundleExecutable": executable, "CFBundleIdentifier": identifier, "CFBundlePackageType": "APPL"]
    try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0).write(to: contents.appendingPathComponent("Info.plist"))
    try Data("sealed".utf8).write(to: contents.appendingPathComponent("Resources/strings.txt"))
    if !executable.contains("/") {
      try FileManager.default.copyItem(atPath: "/usr/bin/true", toPath: contents.appendingPathComponent("MacOS/\(executable)").path)
      try codesign(app)
    }
    return app
  }

  func codesign(_ app: URL) throws {
    let tool = Process()
    tool.executableURL = URL(fileURLWithPath: "/usr/bin/codesign")
    tool.arguments = ["--force", "--sign", "-", app.path]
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
}
