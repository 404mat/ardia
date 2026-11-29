import Darwin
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

  func run(_ script: String, environment: [String: String] = [:], disclaim: DisclaimedSpawn.SetDisclaim? = DisclaimedSpawn.resolveDisclaim()) throws -> Int? {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", script], environment: environment, disclaim: disclaim)
    let status = DisclaimedSpawn.waitForExit(pid)
    XCTAssertEqual(DisclaimedSpawn.reap(pid), status)
    return status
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
    XCTAssertEqual(DisclaimedSpawn.waitForExit(pid), Int(SIGKILL))
    XCTAssertEqual(DisclaimedSpawn.reap(pid), Int(SIGKILL))
  }

  func testWaitingLeavesTheChildUnreapedUntilReap() throws {
    let pid = try DisclaimedSpawn.spawn(shell, arguments: ["-c", "exit 3"], environment: [:])
    XCTAssertEqual(DisclaimedSpawn.waitForExit(pid), 3)
    XCTAssertEqual(kill(pid, 0), 0)
    XCTAssertEqual(DisclaimedSpawn.reap(pid), 3)
    XCTAssertNil(DisclaimedSpawn.reap(pid))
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

  func testRawWaitStatusesDecodeLikeProcess() {
    XCTAssertEqual(DisclaimedSpawn.exitStatus(0), 0)
    XCTAssertEqual(DisclaimedSpawn.exitStatus(7 << 8), 7)
    XCTAssertEqual(DisclaimedSpawn.exitStatus(SIGKILL), Int(SIGKILL))
  }
}
