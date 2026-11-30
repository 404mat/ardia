import XCTest

@testable import ArdiaPluginCore

final class PluginProgramApprovalTests: XCTestCase {
  var root = ""
  var places: ProgramPlaces!
  let tool = PluginProgram(name: "hello-tool", path: "bin/hello")

  override func setUpWithError() throws {
    let made = FileManager.default.temporaryDirectory.appendingPathComponent("plugin-approval-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: made, withIntermediateDirectories: true)
    root = PluginSandbox.resolved(made.path)!
    places = ProgramPlaces(store: "\(root)/Programs", binDir: "\(root)/bin")
  }

  override func tearDownWithError() throws {
    PluginPrograms.unseal(root)
    try? FileManager.default.removeItem(atPath: root)
  }

  var binPath: String { "\(places.binDir)/hello-tool" }
  var pluginStore: String { "\(places.store)/greeter" }

  func makePlugin(version: String = "1.0.0", say: String) throws -> String {
    let folder = "\(root)/plugins/greeter"
    try FileManager.default.createDirectory(atPath: "\(folder)/bin", withIntermediateDirectories: true)
    try #"{"name": "greeter", "version": "\#(version)", "programs": [{"name": "hello-tool", "path": "bin/hello"}]}"#.write(toFile: "\(folder)/plugin.json", atomically: true, encoding: .utf8)
    try "#!/bin/sh\necho \(say)\n".write(toFile: "\(folder)/bin/hello", atomically: true, encoding: .utf8)
    XCTAssertEqual(chmod("\(folder)/bin/hello", 0o755), 0)
    return folder
  }

  struct Approval {
    let approved: String
    let digest: String
  }

  func approve(_ folder: String) throws -> Approval {
    let opened = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { opened.close() }
    guard case .text(let text) = PluginFiles.readManifest(in: opened) else { throw XCTSkip("no manifest") }
    return Approval(approved: PluginFiles.approvalHash(text: text, folderId: opened.id), digest: try PluginPrograms.sourcePayloadDigest(opened).get())
  }

  func sourceRefusal(_ folder: String) throws -> String? {
    let opened = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { opened.close() }
    guard case .failure(let refusal) = PluginPrograms.sourcePayloadDigest(opened) else { return nil }
    return refusal.reason
  }

  func install(_ folder: String, _ approval: Approval, version: String = "1.0.0", programs: [PluginProgram]? = nil, fallback: ProgramFallback? = nil) throws -> Result<ProgramsLinked, FolderRefusal> {
    let opened = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { opened.close() }
    return PluginPrograms.install(
      plugin: "greeter", from: opened, approved: approval.approved, version: version, programs: programs ?? [tool], places: places, expectedDigest: approval.digest,
      mismatch: PluginPrograms.approvalMismatch, fallback: fallback)
  }

  func source(_ approval: Approval, version: String = "1.0.0") -> TrustedProgramCopy {
    TrustedProgramCopy(version: version, approved: approval.approved, digest: approval.digest)
  }

  func attributes(_ path: String) -> [String] {
    let size = listxattr(path, nil, 0, XATTR_NOFOLLOW)
    guard size > 0 else { return [] }
    var names = [CChar](repeating: 0, count: size)
    guard listxattr(path, &names, size, XATTR_NOFOLLOW) == size else { return ["unreadable"] }
    return names.split(separator: 0).map { String(decoding: $0.map { UInt8(bitPattern: $0) }, as: UTF8.self) }.filter { !PluginPrograms.systemAttributes.contains($0) }
  }

  func run(_ path: String) -> String {
    let process = Process()
    process.executableURL = URL(fileURLWithPath: path)
    let pipe = Pipe()
    process.standardOutput = pipe
    try? process.run()
    process.waitUntilExit()
    return String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines)
  }

  func releaseDigest(_ folder: String) throws -> (status: Int32, digest: String) {
    let script = URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("../../../scripts/release/plugin-digest.py").standardized.path
    let process = Process()
    process.executableURL = URL(fileURLWithPath: "/usr/bin/python3")
    process.arguments = [script, folder]
    let pipe = Pipe()
    process.standardOutput = pipe
    process.standardError = Pipe()
    try process.run()
    process.waitUntilExit()
    return (process.terminationStatus, String(decoding: pipe.fileHandleForReading.readDataToEndOfFile(), as: UTF8.self).trimmingCharacters(in: .whitespacesAndNewlines))
  }

  func testTheStoreIsKeyedByTheWholeApprovedDigest() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    let linked = try install(folder, approval).get()
    XCTAssertEqual(linked.version, "1.0.0-\(approval.digest)")
    XCTAssertEqual(PluginPrograms.linkTarget("\(pluginStore)/current"), linked.version)
    XCTAssertEqual(PluginPrograms.payloadDigest("\(pluginStore)/\(linked.version)", keepingCaches: true), approval.digest)
    XCTAssertEqual(run(binPath), "one")
  }

  func testABinaryEditedInPlaceAfterApprovalNeverReachesPATH() throws {
    let folder = try makePlugin(say: "approved")
    let approval = try approve(folder)
    let first = try install(folder, approval).get()
    try "#!/bin/sh\necho edited\n".write(toFile: "\(folder)/bin/hello", atomically: false, encoding: .utf8)
    let relaunch = try install(folder, approval).get()
    XCTAssertFalse(relaunch.fresh, "the approved copy is reused, not the edited folder")
    XCTAssertEqual(relaunch.version, first.version)
    XCTAssertEqual(run(binPath), "approved")
    PluginPrograms.discard("\(pluginStore)/\(first.version)")
    guard case .failure(let refusal) = try install(folder, approval) else { return XCTFail("an edited binary was staged on the old approval") }
    XCTAssertEqual(refusal.reason, PluginPrograms.approvalMismatch)
    XCTAssertEqual(refusal.cause, .mismatch)
    let source = TrustedProgramCopy(version: "1.0.0", approved: approval.approved, digest: approval.digest)
    XCTAssertEqual(PluginPrograms.dropCurrentUnlessTrusted(plugin: "greeter", programs: [tool], places: places, trusted: [source]), .dropped)
    XCTAssertNil(PluginPrograms.linkTarget(binPath), "nothing from the edited folder is left on PATH")
    let fresh = try approve(folder)
    XCTAssertNotEqual(fresh.digest, approval.digest)
    XCTAssertEqual(fresh.approved, approval.approved, "the manifest didn't change, only its files did")
    XCTAssertEqual(try install(folder, fresh).get().linked, ["hello-tool"])
    XCTAssertEqual(run(binPath), "edited", "a fresh approval of the new files puts them on PATH")
  }

  func testATamperedStoreCopyIsntReusedAndTheEditedSourceIsntStagedInItsPlace() throws {
    let folder = try makePlugin(say: "approved")
    let approval = try approve(folder)
    let first = try install(folder, approval).get()
    let copy = "\(pluginStore)/\(first.version)"
    XCTAssertEqual(chmod("\(copy)/bin", 0o755), 0)
    XCTAssertEqual(chmod("\(copy)/bin/hello", 0o755), 0)
    try "#!/bin/sh\necho planted\n".write(toFile: "\(copy)/bin/hello", atomically: false, encoding: .utf8)
    XCTAssertEqual(chmod("\(copy)/bin/hello", 0o555), 0)
    XCTAssertEqual(chmod("\(copy)/bin", 0o555), 0)
    try "#!/bin/sh\necho edited\n".write(toFile: "\(folder)/bin/hello", atomically: false, encoding: .utf8)
    guard case .failure(let refusal) = try install(folder, approval) else { return XCTFail("a tampered copy or an edited source was linked") }
    XCTAssertEqual(refusal.reason, PluginPrograms.approvalMismatch)
    let source = TrustedProgramCopy(version: "1.0.0", approved: approval.approved, digest: approval.digest)
    XCTAssertEqual(PluginPrograms.dropCurrentUnlessTrusted(plugin: "greeter", programs: [tool], places: places, trusted: [source]), .dropped)
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
  }

  func testFilesSwappedBetweenApprovalAndStagingAreRefused() throws {
    let folder = try makePlugin(say: "approved")
    let approval = try approve(folder)
    try FileManager.default.removeItem(atPath: "\(folder)/bin/hello")
    try "#!/bin/sh\necho swapped\n".write(toFile: "\(folder)/bin/hello", atomically: true, encoding: .utf8)
    XCTAssertEqual(chmod("\(folder)/bin/hello", 0o755), 0)
    guard case .failure(let refusal) = try install(folder, approval) else { return XCTFail("a swapped file was staged") }
    XCTAssertEqual(refusal.reason, PluginPrograms.approvalMismatch)
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
    XCTAssertEqual(((try? FileManager.default.contentsOfDirectory(atPath: pluginStore)) ?? []).filter { !$0.hasPrefix(".") }, [], "the refused copy is discarded")
  }

  func testAnExecutableBitFlippedAfterApprovalIsRefused() throws {
    let folder = try makePlugin(say: "approved")
    try "data".write(toFile: "\(folder)/bin/helper", atomically: true, encoding: .utf8)
    let approval = try approve(folder)
    XCTAssertEqual(chmod("\(folder)/bin/helper", 0o755), 0)
    guard case .failure = try install(folder, approval) else { return XCTFail("a file made executable after approval was staged") }
  }

  func testAnInstallWithoutAWellFormedDigestIsRefused() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    for bad in ["", "abc", String(repeating: "A", count: 64), String(approval.digest.prefix(12))] {
      guard case .failure(let refusal) = try install(folder, Approval(approved: approval.approved, digest: bad)) else { return XCTFail("installed with digest \(bad)") }
      XCTAssertEqual(refusal.cause, .mismatch)
    }
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
  }

  func testLinksSpecialFilesAndHardLinksAreRefusedWhenApproving() throws {
    let folder = try makePlugin(say: "one")
    XCTAssertEqual(symlink("/bin/sh", "\(folder)/bin/shell"), 0)
    XCTAssertEqual(try sourceRefusal(folder), "bin/shell is a link; a plugin's programs may not contain links")
    unlink("\(folder)/bin/shell")
    XCTAssertEqual(symlink("/tmp", "\(folder)/lib"), 0)
    XCTAssertEqual(try sourceRefusal(folder), "lib is a link; a plugin's programs may not contain links")
    unlink("\(folder)/lib")
    XCTAssertEqual(link("\(folder)/bin/hello", "\(folder)/bin/twin"), 0)
    XCTAssertEqual(try sourceRefusal(folder), "bin/hello is a hard link; a plugin's programs may not contain links")
    unlink("\(folder)/bin/twin")
    XCTAssertEqual(mkfifo("\(folder)/bin/pipe", 0o644), 0)
    XCTAssertEqual(try sourceRefusal(folder), "bin/pipe isn't a file or a folder")
    unlink("\(folder)/bin/pipe")
    XCTAssertNil(try sourceRefusal(folder))
  }

  func testAFileHardLinkedAfterApprovalIsRefusedAtStaging() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    XCTAssertEqual(link("\(folder)/bin/hello", "\(root)/outside"), 0)
    guard case .failure(let refusal) = try install(folder, approval) else { return XCTFail("a hard-linked program was staged") }
    XCTAssertEqual(refusal.reason, "bin/hello is a hard link; a plugin's programs may not contain links")
  }

  func testReservedAndUnclearNamesAreRefusedWhenApproving() throws {
    let folder = try makePlugin(say: "one")
    for name in [".leases", ".After-Update", ".after-update-claim"] {
      XCTAssertTrue(FileManager.default.createFile(atPath: "\(folder)/\(name)", contents: nil))
      XCTAssertEqual(try sourceRefusal(folder), "\(name) is reserved for Ardia", name)
      unlink("\(folder)/\(name)")
    }
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(folder)/bin/.leases", contents: nil), "a reserved name below the top is an ordinary file")
    XCTAssertNil(try sourceRefusal(folder))
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(folder)/bad\u{1}name", contents: nil))
    XCTAssertEqual(try sourceRefusal(folder), "a name in its folder has control characters")
  }

  func testPycacheFoldersAreSkippedAndPycacheFilesAreKeptTheSameWayEverywhere() throws {
    let folder = try makePlugin(say: "one")
    try FileManager.default.createDirectory(atPath: "\(folder)/lib/__pycache__", withIntermediateDirectories: true)
    try "planted".write(toFile: "\(folder)/lib/__pycache__/x.pyc", atomically: true, encoding: .utf8)
    try "a file that only shares the name".write(toFile: "\(folder)/bin/__pycache__", atomically: true, encoding: .utf8)
    let approval = try approve(folder)
    XCTAssertEqual(approval.digest, PluginPrograms.payloadDigest(folder))
    let release = try releaseDigest(folder)
    XCTAssertEqual(release.status, 0)
    XCTAssertEqual(release.digest, approval.digest, "the release script hashes the same tree")
    try "changed".write(toFile: "\(folder)/lib/__pycache__/x.pyc", atomically: true, encoding: .utf8)
    XCTAssertEqual(try approve(folder).digest, approval.digest, "a cache folder never counts")
    let linked = try install(folder, approval).get()
    let copy = "\(pluginStore)/\(linked.version)"
    XCTAssertFalse(FileManager.default.fileExists(atPath: "\(copy)/lib/__pycache__"), "a cache folder is never copied")
    XCTAssertEqual(try String(contentsOfFile: "\(copy)/bin/__pycache__", encoding: .utf8), "a file that only shares the name", "a file named like a cache is copied")
    XCTAssertEqual(PluginPrograms.payloadDigest(copy, keepingCaches: true), approval.digest)
    try "edited".write(toFile: "\(folder)/bin/__pycache__", atomically: true, encoding: .utf8)
    XCTAssertNotEqual(try approve(folder).digest, approval.digest, "and a file named like a cache counts")
  }

  func testAClonedCopyAndAByteCopyHashAndLookTheSame() throws {
    let folder = try makePlugin(say: "one")
    try FileManager.default.createDirectory(atPath: "\(folder)/lib/deep", withIntermediateDirectories: true)
    try "data".write(toFile: "\(folder)/lib/deep/data.txt", atomically: true, encoding: .utf8)
    XCTAssertEqual(chmod("\(folder)/lib/deep/data.txt", 0o640), 0)
    let source = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { source.close() }
    var trees: [String] = []
    for cloning in [true, false] {
      let target = "\(root)/copy-\(cloning)"
      XCTAssertEqual(mkdir(target, 0o755), 0)
      let destination = open(target, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
      XCTAssertGreaterThanOrEqual(destination, 0)
      XCTAssertNil(PluginPrograms.copyTree(from: source.fd, to: destination, relative: "", cloning: cloning))
      close(destination)
      trees.append(target)
    }
    let digests = trees.map { PluginPrograms.payloadDigest($0, keepingCaches: true) }
    XCTAssertNotNil(digests[0])
    XCTAssertEqual(digests[0], digests[1])
    XCTAssertEqual(digests[0], try PluginPrograms.sourcePayloadDigest(source).get())
    for relative in ["bin/hello", "plugin.json", "lib/deep/data.txt", "lib/deep", "bin"] {
      var cloned = stat()
      var copied = stat()
      XCTAssertEqual(lstat("\(trees[0])/\(relative)", &cloned), 0)
      XCTAssertEqual(lstat("\(trees[1])/\(relative)", &copied), 0)
      XCTAssertEqual(cloned.st_mode, copied.st_mode, relative)
      XCTAssertEqual(cloned.st_nlink == 1, copied.st_nlink == 1, relative)
    }
    XCTAssertTrue(PluginPrograms.seal(trees[0], keepingRootWritable: true))
    XCTAssertTrue(PluginPrograms.seal(trees[1], keepingRootWritable: true))
    XCTAssertEqual(PluginPrograms.payloadDigest(trees[0], keepingCaches: true), PluginPrograms.payloadDigest(trees[1], keepingCaches: true), "sealing keeps both the same")
    XCTAssertEqual(PluginPrograms.payloadDigest(trees[0], keepingCaches: true), digests[0])
  }

  func testAPayloadTooDeepForMacOSPathsIsRefusedBeforeItIsSealed() throws {
    let folder = try makePlugin(say: "one")
    var path = folder
    let segment = String(repeating: "d", count: 200)
    let roomForTheFile = Int(MAXPATHLEN) - 8
    while path.utf8.count + 201 < roomForTheFile {
      path += "/\(segment)"
      XCTAssertEqual(mkdir(path, 0o755), 0)
    }
    let rest = roomForTheFile - path.utf8.count - 1
    if rest > 0 {
      path += "/\(String(repeating: "e", count: rest))"
      XCTAssertEqual(mkdir(path, 0o755), 0)
    }
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(path)/f", contents: Data("x".utf8)))
    let approval = try approve(folder)
    guard case .failure(let refusal) = try install(folder, approval) else { return XCTFail("a payload whose copy can't be addressed was staged") }
    XCTAssertEqual(refusal.reason, "a path in its folder is too long for macOS once it's copied")
    XCTAssertEqual(((try? FileManager.default.contentsOfDirectory(atPath: pluginStore)) ?? []).filter { !$0.hasPrefix(".") || $0.hasPrefix(".stage-") }, [])
  }

  func testACopyMadeUnderTheShortNameIsReusedWhenItMatchesTheApproval() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    let linked = try install(folder, approval).get()
    let earlier = PluginPrograms.legacyVersionFolderName(version: "1.0.0", approved: approval.approved)
    XCTAssertEqual(rename("\(pluginStore)/\(linked.version)", "\(pluginStore)/\(earlier)"), 0)
    XCTAssertTrue(PluginPrograms.swapLink(in: pluginStore, named: PluginPrograms.currentName, to: earlier))
    PluginPrograms.markAfterUpdate(plugin: "greeter", version: earlier, places: places)
    let again = try install(folder, approval).get()
    XCTAssertFalse(again.fresh, "a verified copy from before the full-digest name is kept, with its after-update mark")
    XCTAssertEqual(again.version, earlier)
    XCTAssertFalse(PluginPrograms.needsAfterUpdate(plugin: "greeter", version: again.version, places: places))
    XCTAssertEqual(run(binPath), "one")
  }

  func testAnOlderCopyKeptThroughAFailedUpdateStaysOnlyWhileARecordedApprovalCoversIt() throws {
    let folder = try makePlugin(version: "1.0.0", say: "one")
    let older = try approve(folder)
    let first = try install(folder, older, version: "1.0.0").get()
    _ = try makePlugin(version: "2.0.0", say: "two")
    let newer = try approve(folder)
    try FileManager.default.createDirectory(atPath: places.binDir, withIntermediateDirectories: true)
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(places.binDir)/hello-two", contents: nil))
    let failed = try install(folder, newer, version: "2.0.0", programs: [tool, PluginProgram(name: "hello-two", path: "bin/hello")]).get()
    XCTAssertEqual(failed.kept, first.version)
    XCTAssertEqual(run(binPath), "one")
    let olderSource = TrustedProgramCopy(version: "1.0.0", approved: older.approved, digest: older.digest)
    let newerSource = TrustedProgramCopy(version: "2.0.0", approved: newer.approved, digest: newer.digest)
    XCTAssertEqual(PluginPrograms.dropCurrentUnlessTrusted(plugin: "greeter", programs: [tool], places: places, trusted: [newerSource, olderSource]), .trusted)
    XCTAssertEqual(run(binPath), "one", "an older copy its own recorded approval covers stays")
    XCTAssertEqual(PluginPrograms.dropCurrentUnlessTrusted(plugin: "greeter", programs: [tool], places: places, trusted: [newerSource]), .dropped)
    XCTAssertNil(PluginPrograms.linkTarget(binPath), "one only the replaced approval covered is taken off PATH")
  }

  func testAnUntrustedOlderCopyIsDroppedInTheSameInstallThatRefusesTheUpdate() throws {
    let folder = try makePlugin(version: "1.0.0", say: "one")
    let older = try approve(folder)
    let first = try install(folder, older, version: "1.0.0").get()
    _ = try makePlugin(version: "2.0.0", say: "two")
    let newer = try approve(folder)
    try FileManager.default.createDirectory(atPath: places.binDir, withIntermediateDirectories: true)
    XCTAssertTrue(FileManager.default.createFile(atPath: "\(places.binDir)/hello-two", contents: nil))
    let both = [tool, PluginProgram(name: "hello-two", path: "bin/hello")]
    let covered = try install(folder, newer, version: "2.0.0", programs: both, fallback: ProgramFallback(trusted: [source(newer, version: "2.0.0"), source(older)])).get()
    XCTAssertEqual(covered.kept, first.version, "an older copy a recorded approval covers is kept")
    XCTAssertEqual(run(binPath), "one")
    let uncovered = try install(folder, newer, version: "2.0.0", programs: both, fallback: ProgramFallback(trusted: [source(newer, version: "2.0.0")])).get()
    XCTAssertNil(uncovered.kept, "an older copy no recorded approval covers isn't kept")
    XCTAssertEqual(uncovered.linked, [])
    XCTAssertNil(PluginPrograms.linkTarget("\(pluginStore)/current"), "current is dropped under the same lock, not restored")
    XCTAssertNil(PluginPrograms.linkTarget(binPath), "and nothing of the older copy stays on PATH")
  }

  func testAnUntrustedCurrentIsDroppedWhenStagingTheApprovedFilesFails() throws {
    let folder = try makePlugin(version: "1.0.0", say: "one")
    let older = try approve(folder)
    _ = try install(folder, older, version: "1.0.0").get()
    _ = try makePlugin(version: "2.0.0", say: "two")
    let newer = try approve(folder)
    try "#!/bin/sh\necho edited\n".write(toFile: "\(folder)/bin/hello", atomically: false, encoding: .utf8)
    guard case .failure(let refusal) = try install(folder, newer, version: "2.0.0", fallback: ProgramFallback(trusted: [source(newer, version: "2.0.0")])) else {
      return XCTFail("an edited folder was staged")
    }
    XCTAssertEqual(refusal.cause, .mismatch)
    XCTAssertNil(PluginPrograms.linkTarget("\(pluginStore)/current"))
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
  }

  func testAClonedFileKeepsOnlyTheBytesTheDigestCovers() throws {
    let folder = try makePlugin(say: "one")
    let file = "\(folder)/bin/hello"
    let fork = Array("a resource fork".utf8)
    XCTAssertEqual(setxattr(file, "com.apple.ResourceFork", fork, fork.count, 0, XATTR_NOFOLLOW), 0)
    let note = Array("planted".utf8)
    XCTAssertEqual(setxattr(file, "org.example.note", note, note.count, 0, XATTR_NOFOLLOW), 0)
    XCTAssertTrue(Set(attributes(file)).isSuperset(of: ["com.apple.ResourceFork", "org.example.note"]))
    let approval = try approve(folder)
    let opened = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { opened.close() }
    for cloning in [true, false] {
      let target = "\(root)/copy-\(cloning)"
      XCTAssertEqual(mkdir(target, 0o755), 0)
      let destination = open(target, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
      XCTAssertNil(PluginPrograms.copyTree(from: opened.fd, to: destination, relative: "", cloning: cloning))
      close(destination)
      XCTAssertEqual(attributes("\(target)/bin/hello"), [], "cloning \(cloning) publishes no extended attributes")
      XCTAssertEqual(PluginPrograms.payloadDigest(target, keepingCaches: true), approval.digest)
    }
    let linked = try install(folder, approval).get()
    XCTAssertEqual(attributes("\(pluginStore)/\(linked.version)/bin/hello"), [], "nor does the staged copy on PATH")
  }

  func testDigestAndCopyStopAtTheirEntryByteAndDepthLimits() throws {
    let folder = try makePlugin(say: "one")
    try FileManager.default.createDirectory(atPath: "\(folder)/a/b/c", withIntermediateDirectories: true)
    try Data(repeating: 7, count: 4096).write(to: URL(fileURLWithPath: "\(folder)/a/big.bin"))
    let opened = try XCTUnwrap(PluginFiles.openFolder(folder))
    defer { opened.close() }
    XCTAssertNoThrow(try PluginPrograms.sourcePayloadDigest(opened).get())
    let cases: [(PayloadLimits, String)] = [
      (PayloadLimits(entries: 4), "its folder has more than 4 files and folders"),
      (PayloadLimits(bytes: 1024), "its files add up to more than 0 MB"),
      (PayloadLimits(depth: 2), "a/b is nested too deeply"),
    ]
    for (limits, reason) in cases {
      guard case .failure(let refusal) = PluginPrograms.sourcePayloadDigest(opened, limits: limits) else { return XCTFail("the digest walk ignored \(limits)") }
      XCTAssertEqual(refusal.reason, reason)
      XCTAssertEqual(refusal.cause, .mismatch)
      for cloning in [true, false] {
        let target = "\(root)/limited-\(UUID().uuidString)"
        XCTAssertEqual(mkdir(target, 0o755), 0)
        let destination = open(target, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        defer { close(destination) }
        XCTAssertEqual(PluginPrograms.copyTree(from: opened.fd, to: destination, relative: "", cloning: cloning, budget: PayloadBudget(limits))?.reason, reason, "copy, cloning \(cloning)")
      }
    }
    guard case .failure(let late) = PluginPrograms.sourcePayloadDigest(opened, limits: PayloadLimits(seconds: -1)) else { return XCTFail("an expired walk finished") }
    XCTAssertEqual(late.cause, .timeout)
  }

  func testADeclaredProgramThatLostItsExecuteBitAsksForReviewButABrokenApprovalDoesnt() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    XCTAssertEqual(chmod("\(folder)/bin/hello", 0o644), 0)
    guard case .failure(let changed) = try install(folder, approval) else { return XCTFail("a program that lost its execute bit was linked") }
    XCTAssertEqual(changed.cause, .mismatch, "the files changed since approval, so Settings offers Review…")
    let broken = try approve(folder)
    guard case .failure(let refusal) = try install(folder, broken) else { return XCTFail("a program that isn't executable was linked") }
    XCTAssertEqual(refusal.reason, "its program bin/hello isn't an executable file in its folder")
    XCTAssertNotEqual(refusal.cause, .mismatch, "approving the same files again wouldn't help, so it isn't a review")
  }

  func testAProgramNamedTwiceIsRefusedWithoutTrapping() throws {
    let folder = try makePlugin(say: "one")
    let approval = try approve(folder)
    guard case .failure(let refusal) = try install(folder, approval, programs: [tool, tool]) else { return XCTFail("a duplicate program was linked") }
    XCTAssertEqual(refusal.reason, "it names the same program twice")
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
  }

  func testAPathThatJustFitsMAXPATHLENIsStagedAndOneMoreIsnt() throws {
    let approval = try approve(try makePlugin(say: "one"))
    let target = "\(pluginStore)/\(PluginPrograms.versionFolderName(version: "1.0.0", digest: approval.digest))"
    for extra in [0, 1] {
      PluginPrograms.unseal(root)
      try? FileManager.default.removeItem(atPath: "\(root)/plugins")
      try? FileManager.default.removeItem(atPath: places.store)
      let folder = try makePlugin(say: "one")
      let room = Int(MAXPATHLEN) - 1 - target.utf8.count - 1 + extra
      var relative = ""
      while room - relative.utf8.count > 201 {
        relative += (relative.isEmpty ? "" : "/") + String(repeating: "d", count: 200)
        XCTAssertEqual(mkdir("\(folder)/\(relative)", 0o755), 0)
      }
      let leaf = room - relative.utf8.count - (relative.isEmpty ? 0 : 1)
      relative += (relative.isEmpty ? "" : "/") + String(repeating: "f", count: leaf)
      XCTAssertEqual(relative.utf8.count, room)
      XCTAssertTrue(FileManager.default.createFile(atPath: "\(folder)/\(relative)", contents: Data("x".utf8)))
      let result = try install(folder, try approve(folder))
      if extra == 0 {
        XCTAssertNoThrow(try result.get(), "a copy whose deepest path is MAXPATHLEN - 1 bytes is addressable")
      } else {
        guard case .failure(let refusal) = result else { return XCTFail("a copy one byte past MAXPATHLEN was staged") }
        XCTAssertEqual(refusal.reason, "a path in its folder is too long for macOS once it's copied")
      }
    }
  }

  func testWithdrawingReportsLinksItCouldntRemove() throws {
    let folder = try makePlugin(say: "one")
    _ = try install(folder, try approve(folder)).get()
    XCTAssertEqual(chmod(places.binDir, 0o555), 0)
    defer { chmod(places.binDir, 0o755) }
    XCTAssertFalse(PluginPrograms.withdraw(plugin: "greeter", programs: ["hello-tool"], places: places), "a link left on PATH isn't a withdrawal")
    XCTAssertFalse(PluginPrograms.withdrawAllBut([], places: places))
    XCTAssertEqual(chmod(places.binDir, 0o755), 0)
    XCTAssertTrue(PluginPrograms.withdraw(plugin: "greeter", programs: ["hello-tool"], places: places))
    XCTAssertNil(PluginPrograms.linkTarget(binPath))
    XCTAssertTrue(PluginPrograms.withdrawAllBut([], places: places))
  }

  func testAPycacheLinkIsRefusedByTheReleaseScriptAsByArdia() throws {
    let folder = try makePlugin(say: "one")
    try FileManager.default.createDirectory(atPath: "\(root)/elsewhere", withIntermediateDirectories: true)
    XCTAssertEqual(symlink("\(root)/elsewhere", "\(folder)/bin/__pycache__"), 0)
    XCTAssertEqual(try sourceRefusal(folder), "bin/__pycache__ is a link; a plugin's programs may not contain links")
    XCTAssertNotEqual(try releaseDigest(folder).status, 0)
  }

  func testTheOfficialReleaseDigestMatchesTheDescriptorWalk() throws {
    let folder = try makePlugin(say: "one")
    try FileManager.default.createDirectory(atPath: "\(folder)/lib/empty", withIntermediateDirectories: true)
    try "zz".write(toFile: "\(folder)/lib/zz.txt", atomically: true, encoding: .utf8)
    try "é".write(toFile: "\(folder)/lib/caf\u{e9}.txt", atomically: true, encoding: .utf8)
    try "upper".write(toFile: "\(folder)/lib/Z.txt", atomically: true, encoding: .utf8)
    let release = try releaseDigest(folder)
    XCTAssertEqual(release.status, 0)
    XCTAssertEqual(try approve(folder).digest, release.digest)
    XCTAssertEqual(PluginPrograms.payloadDigest(folder), release.digest)
    XCTAssertEqual(link("\(folder)/lib/zz.txt", "\(folder)/lib/twin.txt"), 0)
    XCTAssertNotEqual(try releaseDigest(folder).status, 0, "the release script refuses a hard link as Ardia does")
    XCTAssertNil(PluginPrograms.payloadDigest(folder))
  }
}
