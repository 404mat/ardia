import Darwin
import Foundation

enum DisclaimedSpawn {
  enum Failure: Error, Equatable {
    case disclaimUnavailable
    case disclaimRefused(Int32)
    case setup(Int32)
    case spawn(Int32)
    case rejected
    case resume(Int32)

    var isDisclaim: Bool {
      switch self {
      case .disclaimUnavailable, .disclaimRefused: return true
      case .setup, .spawn, .rejected, .resume: return false
      }
    }
  }

  enum Ending: Equatable {
    case exited(Int32)
    case signaled(Int32)
  }

  typealias SetDisclaim = @convention(c) (UnsafeMutablePointer<posix_spawnattr_t?>?, Int32) -> Int32

  static let disclaimSymbol = "responsibility_spawnattrs_setdisclaim"
  private static let defaultHandle = UnsafeMutableRawPointer(bitPattern: -2)

  static func resolveDisclaim(lookup: (String) -> UnsafeMutableRawPointer? = { dlsym(defaultHandle, $0) }) -> SetDisclaim? {
    guard let symbol = lookup(disclaimSymbol) else { return nil }
    return unsafeBitCast(symbol, to: SetDisclaim.self)
  }

  static func spawn(_ executable: URL, arguments: [String] = [], environment: [String: String],
                    disclaim: SetDisclaim? = resolveDisclaim(), admit: (pid_t) -> Bool = { _ in true }) throws -> pid_t {
    guard let disclaim else { throw Failure.disclaimUnavailable }
    var attributes: posix_spawnattr_t?
    try check(posix_spawnattr_init(&attributes))
    defer { posix_spawnattr_destroy(&attributes) }
    var noSignals = sigset_t()
    sigemptyset(&noSignals)
    var allSignals = sigset_t()
    sigfillset(&allSignals)
    try check(posix_spawnattr_setsigmask(&attributes, &noSignals))
    try check(posix_spawnattr_setsigdefault(&attributes, &allSignals))
    try check(posix_spawnattr_setflags(&attributes, Int16(POSIX_SPAWN_START_SUSPENDED | POSIX_SPAWN_CLOEXEC_DEFAULT | POSIX_SPAWN_SETSIGMASK | POSIX_SPAWN_SETSIGDEF)))
    let refused = disclaim(&attributes, 1)
    guard refused == 0 else { throw Failure.disclaimRefused(refused) }
    var actions: posix_spawn_file_actions_t?
    try check(posix_spawn_file_actions_init(&actions))
    defer { posix_spawn_file_actions_destroy(&actions) }
    try check(posix_spawn_file_actions_addopen(&actions, STDIN_FILENO, "/dev/null", O_RDONLY, 0))
    try check(posix_spawn_file_actions_addopen(&actions, STDOUT_FILENO, "/dev/null", O_WRONLY, 0))
    try check(posix_spawn_file_actions_addopen(&actions, STDERR_FILENO, "/dev/null", O_WRONLY, 0))
    let argv = try cStrings([executable.path] + arguments)
    defer { argv.forEach { free($0) } }
    let envp = try cStrings(environment.map { "\($0.key)=\($0.value)" })
    defer { envp.forEach { free($0) } }
    var pid: pid_t = 0
    let failed = posix_spawn(&pid, executable.path, &actions, &attributes, argv, envp)
    guard failed == 0 else { throw Failure.spawn(failed) }
    guard admit(pid) else {
      discard(pid)
      throw Failure.rejected
    }
    guard kill(pid, SIGCONT) == 0 else {
      let failure = errno
      discard(pid)
      throw Failure.resume(failure)
    }
    return pid
  }

  static func waitForExit(_ pid: pid_t) -> Ending? {
    var info = siginfo_t()
    while waitid(P_PID, id_t(pid), &info, WEXITED | WNOWAIT) != 0 {
      if errno != EINTR { return nil }
    }
    return ending(code: info.si_code, status: info.si_status)
  }

  @discardableResult
  static func reap(_ pid: pid_t) -> Ending? {
    var raw: Int32 = 0
    while waitpid(pid, &raw, 0) < 0 {
      if errno != EINTR { return nil }
    }
    return ending(raw: raw)
  }

  static func ending(code: Int32, status: Int32) -> Ending? {
    switch code {
    case CLD_EXITED: return .exited(status)
    case CLD_KILLED, CLD_DUMPED: return .signaled(status)
    default: return nil
    }
  }

  static func ending(raw: Int32) -> Ending? {
    let signal = raw & 0x7f
    if signal == 0 { return .exited((raw >> 8) & 0xff) }
    return signal == 0x7f ? nil : .signaled(signal)
  }

  static func cStrings(_ strings: [String], duplicate: (String) -> UnsafeMutablePointer<CChar>? = { strdup($0) },
                       release: (UnsafeMutablePointer<CChar>) -> Void = { free($0) }) throws -> [UnsafeMutablePointer<CChar>?] {
    var made: [UnsafeMutablePointer<CChar>?] = []
    made.reserveCapacity(strings.count + 1)
    for string in strings {
      guard let copy = duplicate(string) else {
        made.forEach { $0.map(release) }
        throw Failure.setup(ENOMEM)
      }
      made.append(copy)
    }
    made.append(nil)
    return made
  }

  private static func discard(_ pid: pid_t) {
    kill(pid, SIGKILL)
    reap(pid)
  }

  private static func check(_ result: Int32) throws {
    guard result == 0 else { throw Failure.setup(result) }
  }
}
