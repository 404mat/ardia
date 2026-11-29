import Darwin
import Foundation

public enum RecoveryKitFormat: String, Sendable {
  case pdf, text

  public var fileName: String { self == .text ? RecoveryKit.textName : RecoveryKit.pdfName }
}

public final class TemporaryRecoveryKits: @unchecked Sendable {
  public static let prefix = "ardia-recovery-kit-"
  public static let defaultLifetime: TimeInterval = 5 * 60
  public static let legacyFolderName = "Ardia Recovery Kit"

  public struct WriteFailed: Error, Equatable {
    public let step: String
    public let code: Int32
  }

  private let root: URL
  private let lifetime: TimeInterval
  private let pid: pid_t
  private let queue = DispatchQueue(label: "ardia.sync.recovery-kits", qos: .utility)
  private let lock = NSLock()
  private var live: [String: DispatchWorkItem] = [:]

  public init(root: URL = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true), lifetime: TimeInterval = TemporaryRecoveryKits.defaultLifetime, pid: pid_t = getpid()) {
    self.root = root
    self.lifetime = lifetime
    self.pid = pid
  }

  public var liveCount: Int {
    lock.lock()
    defer { lock.unlock() }
    return live.count
  }

  public func write(_ data: Data, named name: String) throws -> URL {
    guard !name.isEmpty, !name.contains("/"), name != ".", name != ".." else { throw WriteFailed(step: "name", code: EINVAL) }
    var template = Array(root.appendingPathComponent("\(Self.prefix)\(pid)-XXXXXX", isDirectory: true).path.utf8CString)
    let made = template.withUnsafeMutableBufferPointer { buffer -> String? in
      guard let base = buffer.baseAddress, mkdtemp(base) != nil else { return nil }
      return String(cString: base)
    }
    guard let directory = made else { throw WriteFailed(step: "mkdtemp", code: errno) }
    do {
      try Self.fill(directory: directory, name: name, data: data)
    } catch {
      Self.removeDirectory(directory)
      throw error
    }
    track(directory)
    return URL(fileURLWithPath: directory, isDirectory: true).appendingPathComponent(name, isDirectory: false)
  }

  public func removeAll() {
    lock.lock()
    let directories = live
    live = [:]
    lock.unlock()
    for (directory, expiry) in directories {
      expiry.cancel()
      Self.removeDirectory(directory)
    }
  }

  public func remove(containing url: URL) {
    let directory = url.deletingLastPathComponent().path
    lock.lock()
    let expiry = live.removeValue(forKey: directory)
    lock.unlock()
    guard let expiry else { return }
    expiry.cancel()
    Self.removeDirectory(directory)
  }

  @discardableResult
  public static func removeOrphans(in root: URL = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true), olderThan age: TimeInterval = defaultLifetime, now: Date = Date(), ownPid: pid_t = getpid(), isAlive: (pid_t) -> Bool = TemporaryRecoveryKits.processIsAlive) -> [String] {
    var removed: [String] = []
    let legacy = root.appendingPathComponent(legacyFolderName, isDirectory: true).path
    if isOwnedDirectory(legacy) {
      removeDirectory(legacy)
      removed.append(legacy)
    }
    guard let names = try? FileManager.default.contentsOfDirectory(atPath: root.path) else { return removed }
    for name in names where name.hasPrefix(prefix) {
      let path = root.appendingPathComponent(name, isDirectory: true).path
      var info = stat()
      guard lstat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFDIR, info.st_uid == getuid() else { continue }
      let owner = pidOf(name)
      if owner == ownPid { continue }
      let modified = Date(timeIntervalSince1970: TimeInterval(info.st_mtimespec.tv_sec) + TimeInterval(info.st_mtimespec.tv_nsec) / 1e9)
      let stale = now.timeIntervalSince(modified) >= age
      let orphaned = owner.map { !isAlive($0) } ?? true
      guard stale || orphaned else { continue }
      removeDirectory(path)
      removed.append(path)
    }
    return removed
  }

  public static func processIsAlive(_ pid: pid_t) -> Bool {
    guard pid > 0 else { return false }
    return kill(pid, 0) == 0 || errno == EPERM
  }

  static func pidOf(_ name: String) -> pid_t? {
    guard name.hasPrefix(prefix) else { return nil }
    let rest = name.dropFirst(prefix.count)
    guard let dash = rest.firstIndex(of: "-") else { return nil }
    return pid_t(rest[rest.startIndex..<dash])
  }

  private func track(_ directory: String) {
    let expiry = DispatchWorkItem { [weak self] in
      guard let self else { return }
      self.lock.lock()
      let owned = self.live.removeValue(forKey: directory) != nil
      self.lock.unlock()
      if owned { Self.removeDirectory(directory) }
    }
    lock.lock()
    live[directory] = expiry
    lock.unlock()
    queue.asyncAfter(deadline: .now() + lifetime, execute: expiry)
  }

  private static func fill(directory: String, name: String, data: Data) throws {
    guard chmod(directory, 0o700) == 0 else { throw WriteFailed(step: "chmod", code: errno) }
    let folder = open(directory, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard folder >= 0 else { throw WriteFailed(step: "open directory", code: errno) }
    defer { close(folder) }
    let file = openat(folder, name, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard file >= 0 else { throw WriteFailed(step: "create file", code: errno) }
    defer { close(file) }
    guard fchmod(file, 0o600) == 0 else { throw WriteFailed(step: "fchmod", code: errno) }
    try data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
      guard var next = bytes.baseAddress else { return }
      var left = bytes.count
      while left > 0 {
        let wrote = Darwin.write(file, next, left)
        if wrote < 0 {
          if errno == EINTR { continue }
          throw WriteFailed(step: "write", code: errno)
        }
        left -= wrote
        next = next.advanced(by: wrote)
      }
    }
    guard fsync(file) == 0 else { throw WriteFailed(step: "fsync", code: errno) }
  }

  private static func isOwnedDirectory(_ path: String) -> Bool {
    var info = stat()
    return lstat(path, &info) == 0 && (info.st_mode & S_IFMT) == S_IFDIR && info.st_uid == getuid()
  }

  private static func removeDirectory(_ path: String) {
    guard isOwnedDirectory(path) else {
      var info = stat()
      if lstat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFLNK { unlink(path) }
      return
    }
    try? FileManager.default.removeItem(atPath: path)
  }
}
