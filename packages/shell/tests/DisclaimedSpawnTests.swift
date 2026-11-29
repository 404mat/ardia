import Darwin
import Security
import XCTest
@testable import ArdiaUpdaterCore

final class DisclaimedSpawnTests: XCTestCase {
  static var disclaimSeen: Int32 = -1
  var scratch: URL!
  let shell = URL(fileURLWithPath: "/bin/sh")

  override func setUpWithError() throws {
    scratch = FileManager.default.temporaryDirectory.appendingPathComponent("disclaimed-spawn-\(UUID().uuidString)", isDirectory: true)
    try FileManager.default.createDirectory(at: scratch, withIntermediateDirectories: true)
    Self.disclaimSeen = -1
  }

  override func tearDownWithError() throws {
    try? FileManager.default.removeItem(at: scratch)
  }

  func run(_ script: String, environment: [String: String] = [:], disclaim: DisclaimedSpawn.SetDisclaim? = DisclaimedSpawn.resolveDisclaim(),
           admit: (pid_t) -> Bool = { _ in true }) throws -> Int? {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", script], environment: environment, disclaim: disclaim, admit: admit)
    let ending = DisclaimedSpawn.waitForExit(pid)
    XCTAssertEqual(DisclaimedSpawn.reap(pid), ending)
    guard case .exited(let code) = ending else { return nil }
    return Int(code)
  }

  func designatedRequirement(of path: String) throws -> SecRequirement {
    var code: SecStaticCode?
    var requirement: SecRequirement?
    XCTAssertEqual(SecStaticCodeCreateWithPath(URL(fileURLWithPath: path) as CFURL, [], &code), errSecSuccess)
    XCTAssertEqual(SecCodeCopyDesignatedRequirement(try XCTUnwrap(code), [], &requirement), errSecSuccess)
    return try XCTUnwrap(requirement)
  }

  func requirement(_ text: String) throws -> SecRequirement {
    var requirement: SecRequirement?
    XCTAssertEqual(SecRequirementCreateWithString(text as CFString, [], &requirement), errSecSuccess)
    return try XCTUnwrap(requirement)
  }

  func isStopped(_ pid: pid_t) -> Bool {
    var info = proc_bsdinfo()
    let size = Int32(MemoryLayout<proc_bsdinfo>.size)
    return proc_pidinfo(pid, PROC_PIDTBSDINFO, 0, &info, size) == size && info.pbi_status == UInt32(SSTOP)
  }

  func testTheDisclaimCallResolvesOnThisMac() {
    XCTAssertNotNil(DisclaimedSpawn.resolveDisclaim())
  }

  func testAChildRunsWithItsEnvironmentAndReportsItsExitStatus() throws {
    XCTAssertEqual(try run("exit 7"), 7)
    XCTAssertEqual(try run("[ \"$ARDIA_PREWARM\" = 1 ] && [ -z \"$HOME\" ]", environment: ["ARDIA_PREWARM": "1"]), 0)
  }

  func testAKilledChildReportsTheSignal() throws {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "sleep 30"], environment: [:])
    kill(pid, SIGKILL)
    XCTAssertEqual(DisclaimedSpawn.waitForExit(pid), .signaled(SIGKILL))
    XCTAssertEqual(DisclaimedSpawn.reap(pid), .signaled(SIGKILL))
  }

  func testExitingWithNineIsAnExitNotASignal() throws {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "exit 9"], environment: [:])
    XCTAssertEqual(DisclaimedSpawn.waitForExit(pid), .exited(9))
    XCTAssertEqual(DisclaimedSpawn.reap(pid), .exited(9))
  }

  func testWaitingLeavesTheChildUnreapedUntilReap() throws {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "exit 3"], environment: [:])
    XCTAssertEqual(DisclaimedSpawn.waitForExit(pid), .exited(3))
    XCTAssertEqual(kill(pid, 0), 0)
    XCTAssertEqual(DisclaimedSpawn.reap(pid), .exited(3))
    XCTAssertNil(DisclaimedSpawn.reap(pid))
  }

  func testTheChildWaitsSuspendedUntilItIsAdmitted() throws {
    let marker = scratch.appendingPathComponent("ran")
    var stoppedWhileChecked = false
    var markerWhileChecked = true
    XCTAssertEqual(try run("touch '\(marker.path)'", admit: { pid in
      usleep(300_000)
      stoppedWhileChecked = self.isStopped(pid)
      markerWhileChecked = FileManager.default.fileExists(atPath: marker.path)
      return true
    }), 0)
    XCTAssertTrue(stoppedWhileChecked)
    XCTAssertFalse(markerWhileChecked)
    XCTAssertTrue(FileManager.default.fileExists(atPath: marker.path))
  }

  func testARefusedChildIsKilledAndReapedBeforeItRuns() throws {
    let marker = scratch.appendingPathComponent("ran")
    var refusedPid: pid_t = 0
    XCTAssertThrowsError(try run("touch '\(marker.path)'", admit: { pid in
      refusedPid = pid
      return false
    })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
      XCTAssertFalse((error as? DisclaimedSpawn.Failure)?.isDisclaim ?? true)
    }
    XCTAssertGreaterThan(refusedPid, 0)
    XCTAssertEqual(kill(refusedPid, 0), -1)
    XCTAssertEqual(errno, ESRCH)
    usleep(200_000)
    XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
  }

  func admits(_ pid: pid_t, _ requirement: SecRequirement, launchedFrom expected: [URL], expecting verified: Set<Data>? = nil) -> Bool {
    guard let verified = verified ?? PrivateBundleCopy.verifiedCdhashes(of: shell, executable: shell, requirement) else { return false }
    return PrivateBundleCopy.admits(pid, requirement, expecting: verified, launchedFrom: expected, recheck: shell, executable: shell)
  }

  func testTheLiveSignatureOfASuspendedSystemBinaryIsAdmitted() throws {
    let own = try designatedRequirement(of: shell.path)
    let slices = try XCTUnwrap(PrivateBundleCopy.verifiedCdhashes(of: shell, executable: shell, own))
    XCTAssertEqual(slices.count, try XCTUnwrap(PrivateBundleCopy.sliceOffsets(of: shell)).count)
    XCTAssertEqual(try run("exit 4", admit: { self.admits($0, own, launchedFrom: [self.shell]) }), 4)
  }

  func testALiveSignatureOtherThanTheVerifiedOneIsRefused() throws {
    let marker = scratch.appendingPathComponent("ran")
    let anyApple = try requirement("anchor apple")
    let truth = URL(fileURLWithPath: "/usr/bin/true")
    let other = try XCTUnwrap(PrivateBundleCopy.verifiedCdhashes(of: truth, executable: truth, anyApple))
    XCTAssertThrowsError(try run("touch '\(marker.path)'", admit: { self.admits($0, anyApple, launchedFrom: [self.shell], expecting: other) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
    usleep(200_000)
    XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
  }

  func testASuspendedChildWithAnotherSignatureIsRefused() throws {
    let marker = scratch.appendingPathComponent("ran")
    let stranger = try requirement("identifier \"dev.ardia.someoneelse\"")
    XCTAssertThrowsError(try run("touch '\(marker.path)'", admit: { self.admits($0, stranger, launchedFrom: [self.shell], expecting: [Data(repeating: 1, count: 20)]) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
    let own = try designatedRequirement(of: shell.path)
    let elsewhere = URL(fileURLWithPath: "/usr/bin/true")
    XCTAssertThrowsError(try run("touch '\(marker.path)'", admit: { self.admits($0, own, launchedFrom: [elsewhere]) })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .rejected)
    }
    usleep(200_000)
    XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
  }

  func testAGoneProcessIsNeverAdmitted() throws {
    let own = try designatedRequirement(of: shell.path)
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "exit 0"], environment: [:])
    DisclaimedSpawn.reap(pid)
    XCTAssertFalse(admits(pid, own, launchedFrom: [shell]))
  }

  func testAFailedStringCopyFreesTheOnesBeforeIt() {
    var freed: [String] = []
    var made = 0
    XCTAssertThrowsError(try DisclaimedSpawn.cStrings(["a", "b", "c"], duplicate: { string in
      made += 1
      return made == 3 ? nil : strdup(string)
    }, release: { pointer in
      freed.append(String(cString: pointer))
      free(pointer)
    })) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .setup(ENOMEM))
    }
    XCTAssertEqual(freed, ["a", "b"])
    let strings = try? DisclaimedSpawn.cStrings(["x", "y"])
    XCTAssertEqual(strings?.count, 3)
    XCTAssertEqual(strings?.last.map { $0 == nil }, true)
    strings?.forEach { free($0) }
  }

  func testWithoutTheDisclaimCallNothingIsLaunched() {
    let marker = scratch.appendingPathComponent("ran")
    XCTAssertNil(DisclaimedSpawn.resolveDisclaim { _ in nil })
    XCTAssertThrowsError(try run("touch '\(marker.path)'", disclaim: nil)) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .disclaimUnavailable)
      XCTAssertTrue((error as? DisclaimedSpawn.Failure)?.isDisclaim == true)
    }
    XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
  }

  func testARefusedDisclaimLaunchesNothing() {
    let marker = scratch.appendingPathComponent("ran")
    let refuse: DisclaimedSpawn.SetDisclaim = { _, _ in EINVAL }
    XCTAssertThrowsError(try run("touch '\(marker.path)'", disclaim: refuse)) { error in
      XCTAssertEqual(error as? DisclaimedSpawn.Failure, .disclaimRefused(EINVAL))
    }
    XCTAssertFalse(FileManager.default.fileExists(atPath: marker.path))
  }

  func testTheDisclaimIsAskedForOnTheSpawnAttributes() throws {
    let record: DisclaimedSpawn.SetDisclaim = { attributes, disclaim in
      DisclaimedSpawnTests.disclaimSeen = attributes == nil ? -2 : disclaim
      return 0
    }
    XCTAssertEqual(try run("exit 0", disclaim: record), 0)
    XCTAssertEqual(Self.disclaimSeen, 1)
  }

  func testTheChildIsResponsibleForItself() throws {
    typealias ResponsibleFor = @convention(c) (pid_t) -> pid_t
    guard let symbol = dlsym(UnsafeMutableRawPointer(bitPattern: -2), "responsibility_get_pid_responsible_for_pid") else {
      throw XCTSkip("responsibility_get_pid_responsible_for_pid isn't available")
    }
    let responsible = unsafeBitCast(symbol, to: ResponsibleFor.self)
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "sleep 30"], environment: [:])
    defer {
      kill(pid, SIGKILL)
      DisclaimedSpawn.reap(pid)
    }
    XCTAssertEqual(responsible(pid), pid)
    let inherited: DisclaimedSpawn.SetDisclaim = { _, _ in 0 }
    let other = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "sleep 30"], environment: [:], disclaim: inherited)
    defer {
      kill(other, SIGKILL)
      DisclaimedSpawn.reap(other)
    }
    XCTAssertEqual(responsible(other), responsible(getpid()))
  }

  func testTheChildInheritsNoOpenFiles() throws {
    let file = scratch.appendingPathComponent("leak")
    FileManager.default.createFile(atPath: file.path, contents: Data())
    let fd = open(file.path, O_WRONLY)
    XCTAssertGreaterThan(fd, 2)
    defer { close(fd) }
    XCTAssertNotEqual(try run("echo leaked >&\(fd)"), 0)
    XCTAssertEqual(try Data(contentsOf: file), Data())
  }

  func testTheChildsOutputGoesNowhere() throws {
    var pipeEnds: [Int32] = [0, 0]
    XCTAssertEqual(pipe(&pipeEnds), 0)
    let saved = dup(STDOUT_FILENO)
    dup2(pipeEnds[1], STDOUT_FILENO)
    let status = try run("echo printed")
    dup2(saved, STDOUT_FILENO)
    close(saved)
    close(pipeEnds[1])
    var byte: UInt8 = 0
    XCTAssertEqual(status, 0)
    XCTAssertEqual(read(pipeEnds[0], &byte, 1), 0)
    close(pipeEnds[0])
  }

  func testWaitStatusesTellAnExitFromASignal() {
    XCTAssertEqual(DisclaimedSpawn.ending(raw: 0), .exited(0))
    XCTAssertEqual(DisclaimedSpawn.ending(raw: 7 << 8), .exited(7))
    XCTAssertEqual(DisclaimedSpawn.ending(raw: 9 << 8), .exited(9))
    XCTAssertEqual(DisclaimedSpawn.ending(raw: SIGKILL), .signaled(SIGKILL))
    XCTAssertEqual(DisclaimedSpawn.ending(code: CLD_EXITED, status: 9), .exited(9))
    XCTAssertEqual(DisclaimedSpawn.ending(code: CLD_KILLED, status: 9), .signaled(9))
    XCTAssertEqual(DisclaimedSpawn.ending(code: CLD_DUMPED, status: SIGSEGV), .signaled(SIGSEGV))
    XCTAssertNil(DisclaimedSpawn.ending(code: CLD_STOPPED, status: SIGSTOP))
  }
}
