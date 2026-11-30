import Darwin
import Foundation

public enum RecoveryKitFormat: String, Sendable {
  case pdf, text

  public var fileName: String { self == .text ? RecoveryKit.textName : RecoveryKit.pdfName }
}

public struct RecoveryKitWriteFailed: Error, Equatable {
  public let step: String
  public let code: Int32
}

enum RecoveryKitFiles {
  static let largestName = 255

  static func isSafeName(_ name: String) -> Bool {
    !name.isEmpty && name != "." && name != ".." && !name.contains("/") && !name.unicodeScalars.contains("\0") && name.utf8.count <= largestName
  }

  static func writeAll(_ data: Data, to file: Int32) throws {
    try data.withUnsafeBytes { (bytes: UnsafeRawBufferPointer) in
      guard var next = bytes.baseAddress else { return }
      var left = bytes.count
      while left > 0 {
        let wrote = Darwin.write(file, next, left)
        if wrote < 0 {
          if errno == EINTR { continue }
          throw RecoveryKitWriteFailed(step: "write", code: errno)
        }
        left -= wrote
        next = next.advanced(by: wrote)
      }
    }
    guard fsync(file) == 0 else { throw RecoveryKitWriteFailed(step: "fsync", code: errno) }
  }

  static func entries(of folder: Int32) -> [String]? {
    let listing = dup(folder)
    guard listing >= 0 else { return nil }
    guard let stream = fdopendir(listing) else {
      close(listing)
      return nil
    }
    defer { closedir(stream) }
    var names: [String] = []
    while let entry = readdir(stream) {
      let name = withUnsafePointer(to: &entry.pointee.d_name) { pointer in
        pointer.withMemoryRebound(to: CChar.self, capacity: Int(entry.pointee.d_namlen) + 1) { String(cString: $0) }
      }
      if name != "." && name != ".." { names.append(name) }
    }
    return names
  }

  static func created(_ info: stat) -> Date {
    Date(timeIntervalSince1970: TimeInterval(info.st_birthtimespec.tv_sec) + TimeInterval(info.st_birthtimespec.tv_nsec) / 1e9)
  }
}

public final class TemporaryRecoveryKits: @unchecked Sendable {
  public static let prefix = "ardia-recovery-kit-"
  public static let defaultLifetime: TimeInterval = 5 * 60
  public static let legacyFolderName = "Ardia Recovery Kit"
  public static let kitFileNames: Set<String> = [RecoveryKit.pdfName, RecoveryKit.textName]

  public typealias WriteFailed = RecoveryKitWriteFailed

  private static let randomLength = 6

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
    guard RecoveryKitFiles.isSafeName(name) else { throw WriteFailed(step: "name", code: EINVAL) }
    var template = Array(root.appendingPathComponent("\(Self.prefix)\(pid)-\(String(repeating: "X", count: Self.randomLength))", isDirectory: true).path.utf8CString)
    let made = template.withUnsafeMutableBufferPointer { buffer -> String? in
      guard let base = buffer.baseAddress, mkdtemp(base) != nil else { return nil }
      return String(cString: base)
    }
    guard let directory = made else { throw WriteFailed(step: "mkdtemp", code: errno) }
    let folder = URL(fileURLWithPath: directory, isDirectory: true).lastPathComponent
    do {
      try Self.fill(directory: directory, name: name, data: data)
    } catch {
      remove(folder: folder)
      throw error
    }
    track(folder)
    return URL(fileURLWithPath: directory, isDirectory: true).appendingPathComponent(name, isDirectory: false)
  }

  public func removeAll() {
    lock.lock()
    let folders = live
    live = [:]
    lock.unlock()
    for (folder, expiry) in folders {
      expiry.cancel()
      remove(folder: folder)
    }
  }

  public func remove(containing url: URL) {
    let directory = url.deletingLastPathComponent()
    guard directory.deletingLastPathComponent().standardizedFileURL.path == root.standardizedFileURL.path else { return }
    let folder = directory.lastPathComponent
    lock.lock()
    let expiry = live.removeValue(forKey: folder)
    lock.unlock()
    guard let expiry else { return }
    expiry.cancel()
    remove(folder: folder)
  }

  @discardableResult
  public static func removeOrphans(in root: URL = URL(fileURLWithPath: NSTemporaryDirectory(), isDirectory: true), olderThan age: TimeInterval = defaultLifetime, now: Date = Date(), started: (pid_t) -> Date? = TemporaryRecoveryKits.processStart) -> [String] {
    let rootFolder = open(root.path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)
    guard rootFolder >= 0 else { return [] }
    defer { close(rootFolder) }
    guard let names = RecoveryKitFiles.entries(of: rootFolder) else { return [] }
    var removed: [String] = []
    for name in names {
      let path = root.appendingPathComponent(name, isDirectory: true).path
      if name == legacyFolderName {
        if removeFolder(name, in: rootFolder, allowing: kitFileNames) { removed.append(path) }
        continue
      }
      guard let owner = pidOf(name) else { continue }
      var info = stat()
      guard fstatat(rootFolder, name, &info, AT_SYMLINK_NOFOLLOW) == 0, (info.st_mode & S_IFMT) == S_IFDIR, info.st_uid == getuid() else { continue }
      let created = RecoveryKitFiles.created(info)
      let orphaned: Bool
      if now.timeIntervalSince(created) >= age {
        orphaned = true
      } else if let ownerStarted = started(owner) {
        orphaned = created < ownerStarted
      } else {
        orphaned = true
      }
      guard orphaned, removeFolder(name, in: rootFolder, allowing: kitFileNames) else { continue }
      removed.append(path)
    }
    return removed
  }

  public static func processStart(_ pid: pid_t) -> Date? {
    guard pid > 0 else { return nil }
    var mib: [Int32] = [CTL_KERN, KERN_PROC, KERN_PROC_PID, pid]
    var info = kinfo_proc()
    var size = MemoryLayout<kinfo_proc>.stride
    guard sysctl(&mib, u_int(mib.count), &info, &size, nil, 0) == 0, size > 0, info.kp_proc.p_pid == pid else { return nil }
    let start = info.kp_proc.p_un.__p_starttime
    return Date(timeIntervalSince1970: TimeInterval(start.tv_sec) + TimeInterval(start.tv_usec) / 1e6)
  }

  public static func processIsAlive(_ pid: pid_t) -> Bool { processStart(pid) != nil }

  static func pidOf(_ name: String) -> pid_t? {
    guard name.hasPrefix(prefix) else { return nil }
    let rest = name.dropFirst(prefix.count)
    guard let dash = rest.firstIndex(of: "-") else { return nil }
    let digits = rest[rest.startIndex..<dash]
    let random = rest[rest.index(after: dash)...]
    guard !digits.isEmpty, digits.utf8.allSatisfy({ (0x30...0x39).contains($0) }), digits.first != "0",
          random.utf8.count == randomLength, random.utf8.allSatisfy({ isAlphanumeric($0) }),
          let pid = pid_t(digits), pid > 0 else { return nil }
    return pid
  }

  private static func isAlphanumeric(_ byte: UInt8) -> Bool {
    (0x30...0x39).contains(byte) || (0x41...0x5A).contains(byte) || (0x61...0x7A).contains(byte)
  }

  private func track(_ folder: String) {
    let expiry = DispatchWorkItem { [weak self] in
      guard let self else { return }
      self.lock.lock()
      let owned = self.live.removeValue(forKey: folder) != nil
      self.lock.unlock()
      if owned { self.remove(folder: folder) }
    }
    lock.lock()
    live[folder] = expiry
    lock.unlock()
    queue.asyncAfter(wallDeadline: .now() + lifetime, execute: expiry)
  }

  private func remove(folder: String) {
    let rootFolder = open(root.path, O_RDONLY | O_DIRECTORY | O_CLOEXEC)
    guard rootFolder >= 0 else { return }
    defer { close(rootFolder) }
    Self.removeFolder(folder, in: rootFolder, allowing: nil)
  }

  @discardableResult
  static func removeFolder(_ name: String, in rootFolder: Int32, allowing allowed: Set<String>?) -> Bool {
    var info = stat()
    guard fstatat(rootFolder, name, &info, AT_SYMLINK_NOFOLLOW) == 0, (info.st_mode & S_IFMT) == S_IFDIR, info.st_uid == getuid() else { return false }
    let folder = openat(rootFolder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard folder >= 0 else { return false }
    defer { close(folder) }
    var opened = stat()
    guard fstat(folder, &opened) == 0, opened.st_dev == info.st_dev, opened.st_ino == info.st_ino else { return false }
    guard let files = RecoveryKitFiles.entries(of: folder) else { return false }
    for file in files {
      var fileInfo = stat()
      guard fstatat(folder, file, &fileInfo, AT_SYMLINK_NOFOLLOW) == 0, (fileInfo.st_mode & S_IFMT) == S_IFREG else { return false }
      if let allowed, !allowed.contains(file) { return false }
    }
    for file in files where unlinkat(folder, file, 0) != 0 { return false }
    return unlinkat(rootFolder, name, AT_REMOVEDIR) == 0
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
    try RecoveryKitFiles.writeAll(data, to: file)
  }
}

public final class RecoveryKitDestination: @unchecked Sendable {
  public struct Staged: Sendable {
    let name: String
  }

  public let name: String
  public let path: String
  private let folder: Int32

  public init(chosen url: URL) throws {
    guard url.isFileURL else { throw RecoveryKitWriteFailed(step: "destination", code: EINVAL) }
    let name = url.lastPathComponent
    guard RecoveryKitFiles.isSafeName(name) else { throw RecoveryKitWriteFailed(step: "name", code: EINVAL) }
    let parent = url.deletingLastPathComponent().path
    let folder = open(parent, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard folder >= 0 else { throw RecoveryKitWriteFailed(step: "open folder", code: errno) }
    self.name = name
    self.path = url.path
    self.folder = folder
  }

  deinit { close(folder) }

  public func stage(_ data: Data) throws -> Staged {
    let staging = ".ardia-recovery-kit-\(UUID().uuidString).saving"
    let file = openat(folder, staging, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard file >= 0 else { throw RecoveryKitWriteFailed(step: "create file", code: errno) }
    do {
      defer { close(file) }
      guard fchmod(file, 0o600) == 0 else { throw RecoveryKitWriteFailed(step: "fchmod", code: errno) }
      try RecoveryKitFiles.writeAll(data, to: file)
    } catch {
      unlinkat(folder, staging, 0)
      throw error
    }
    return Staged(name: staging)
  }

  public func commit(_ staged: Staged) throws {
    guard renameat(folder, staged.name, folder, name) == 0 else {
      let code = errno
      unlinkat(folder, staged.name, 0)
      throw RecoveryKitWriteFailed(step: "rename", code: code)
    }
  }

  public func discard(_ staged: Staged) {
    unlinkat(folder, staged.name, 0)
  }
}
