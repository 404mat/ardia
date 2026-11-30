import CryptoKit
import Darwin
import Foundation

struct PayloadLimits: Equatable {
  var depth = 64
  var entries = 20_000
  var bytes: Int64 = 1 << 30
  var seconds: Double = 120

  static let standard = PayloadLimits()
}

final class PayloadBudget {
  let limits: PayloadLimits
  private(set) var entries = 0
  private(set) var bytes: Int64 = 0
  private let deadline: UInt64

  init(_ limits: PayloadLimits = .standard) {
    self.limits = limits
    deadline = clock_gettime_nsec_np(CLOCK_UPTIME_RAW) &+ UInt64(max(0, limits.seconds) * 1_000_000_000)
  }

  var entriesLeft: Int { max(0, limits.entries - entries) }

  func charge(entries count: Int) -> FolderRefusal? {
    entries += count
    guard entries <= limits.entries else { return FolderRefusal(reason: "its folder has more than \(limits.entries) files and folders", cause: .mismatch) }
    return expired()
  }

  func charge(bytes count: Int64) -> FolderRefusal? {
    bytes += max(0, count)
    guard bytes <= limits.bytes else { return FolderRefusal(reason: "its files add up to more than \(limits.bytes >> 20) MB", cause: .mismatch) }
    return expired()
  }

  func refund(bytes count: Int64) {
    bytes -= max(0, count)
  }

  func tooDeep(_ depth: Int, _ place: String) -> FolderRefusal? {
    depth < limits.depth ? nil : FolderRefusal(reason: "\(place) is nested too deeply", cause: .mismatch)
  }

  func expired() -> FolderRefusal? {
    clock_gettime_nsec_np(CLOCK_UPTIME_RAW) > deadline ? FolderRefusal(reason: "its files took too long to read", cause: .timeout) : nil
  }
}

extension PluginPrograms {
  static var maxDepth: Int { PayloadLimits.standard.depth }

  static func longestPath(_ folder: Int32, depth: Int = 0) -> Int? {
    guard depth < maxDepth, let names = entryNames(folder) else { return nil }
    var longest = 0
    for bytes in names {
      longest = max(longest, bytes.count)
      let name = String(decoding: bytes, as: UTF8.self)
      var info = stat()
      guard fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0 else { return nil }
      guard (info.st_mode & S_IFMT) == S_IFDIR else { continue }
      let child = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
      guard child >= 0 else { return nil }
      defer { close(child) }
      guard let below = longestPath(child, depth: depth + 1) else { return nil }
      if below > 0 { longest = max(longest, bytes.count + 1 + below) }
    }
    return longest
  }

  static func entryNames(_ folder: Int32, upTo limit: Int = Int.max) -> [[UInt8]]? {
    let listing = dup(folder)
    guard listing >= 0, let directory = fdopendir(listing) else {
      if listing >= 0 { close(listing) }
      return nil
    }
    defer { closedir(directory) }
    rewinddir(directory)
    var names: [[UInt8]] = []
    while true {
      errno = 0
      guard let entry = readdir(directory) else { break }
      let name = withUnsafeBytes(of: entry.pointee.d_name) { Array($0.prefix(Int(entry.pointee.d_namlen))) }
      if name != [0x2E] && name != [0x2E, 0x2E] { names.append(name) }
      if names.count > limit { return names }
    }
    return errno == 0 ? names : nil
  }

  static func plainName(_ bytes: [UInt8]) -> String? {
    guard !bytes.isEmpty, !bytes.contains(0x2F), !bytes.contains(0), let name = String(validatingUTF8: bytes.map { CChar(bitPattern: $0) } + [0]) else { return nil }
    return name
  }

  static func hasControlCharacters(_ name: String) -> Bool {
    name.unicodeScalars.contains { $0.value < 0x20 || $0.value == 0x7f }
  }

  enum ReservedNames {
    case skip
    case refuse
    case keep
  }

  static func payloadDigest(_ root: String, keepingCaches: Bool = false, skippingReserved: Bool = true, limits: PayloadLimits = .standard) -> String? {
    let fd = open(root, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard fd >= 0 else { return nil }
    defer { close(fd) }
    return try? payloadDigest(folder: fd, keepingCaches: keepingCaches, reserved: skippingReserved ? .skip : .keep, limits: limits).get()
  }

  static func sourcePayloadDigest(_ folder: OpenedFolder, limits: PayloadLimits = .standard) -> Result<String, FolderRefusal> {
    payloadDigest(folder: folder.fd, keepingCaches: false, reserved: .refuse, limits: limits)
  }

  static func payloadDigest(folder: Int32, keepingCaches: Bool, reserved names: ReservedNames, limits: PayloadLimits = .standard) -> Result<String, FolderRefusal> {
    var lines: [([UInt8], Data)] = []
    let budget = PayloadBudget(limits)
    if let problem = payloadLines(folder, relative: [], keepingCaches: keepingCaches, reserved: names, depth: 0, budget: budget, into: &lines) {
      return .failure(problem)
    }
    var listing = Data()
    for (_, line) in lines.sorted(by: { $0.0.lexicographicallyPrecedes($1.0) }) { listing.append(line) }
    return .success(SHA256.hash(data: listing).map { String(format: "%02x", $0) }.joined())
  }

  private static func payloadLines(
    _ folder: Int32, relative: [UInt8], keepingCaches: Bool, reserved names: ReservedNames, depth: Int, budget: PayloadBudget, into lines: inout [([UInt8], Data)]
  ) -> FolderRefusal? {
    let place = relative.isEmpty ? "its folder" : String(decoding: relative, as: UTF8.self)
    let changed = { (reason: String) in FolderRefusal(reason: reason, cause: .mismatch) }
    let unreadable = { (reason: String) in FolderRefusal(reason: reason, cause: FailureCause(errno: errno)) }
    if let problem = budget.tooDeep(depth, place) { return problem }
    guard let entries = entryNames(folder, upTo: budget.entriesLeft) else { return unreadable("\(place) couldn't be read") }
    if let problem = budget.charge(entries: entries.count) { return problem }
    for bytes in entries {
      guard let name = plainName(bytes) else { return changed("a name in \(place) isn't a plain file name") }
      if hasControlCharacters(name) { return changed("a name in \(place) has control characters") }
      let path = relative.isEmpty ? bytes : relative + [0x2F] + bytes
      let shown = String(decoding: path, as: UTF8.self)
      if relative.isEmpty {
        switch names {
        case .skip where runtimeNames.contains(name): continue
        case .refuse where isReserved(name): return changed("\(shown) is reserved for Ardia")
        default: break
        }
      }
      var info = stat()
      guard fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0 else { return unreadable("\(shown) couldn't be read") }
      switch info.st_mode & S_IFMT {
      case S_IFDIR:
        if name == caches && !keepingCaches { continue }
        let child = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard child >= 0 else { return unreadable("\(shown) couldn't be read") }
        defer { close(child) }
        var opened = stat()
        guard fstat(child, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFDIR, opened.st_dev == info.st_dev, opened.st_ino == info.st_ino else {
          return changed("\(shown) changed while Ardia read it")
        }
        lines.append((path, Data("d ".utf8) + Data(path) + Data("\n".utf8)))
        if let problem = payloadLines(child, relative: path, keepingCaches: keepingCaches, reserved: names, depth: depth + 1, budget: budget, into: &lines) { return problem }
      case S_IFREG:
        let file = openat(folder, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard file >= 0 else { return unreadable("\(shown) couldn't be read") }
        defer { close(file) }
        var opened = stat()
        guard fstat(file, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFREG, opened.st_dev == info.st_dev, opened.st_ino == info.st_ino else {
          return changed("\(shown) changed while Ardia read it")
        }
        guard opened.st_nlink == 1 else { return changed("\(shown) is a hard link; a plugin's programs may not contain links") }
        let digest: String
        switch fileDigest(file, budget: budget) {
        case .failure(let problem): return problem.cause == .io ? FolderRefusal(reason: "\(shown) couldn't be read", cause: .io) : problem
        case .success(let found): digest = found
        }
        var after = stat()
        guard fstat(file, &after) == 0, after.st_size == opened.st_size, after.st_mtimespec.tv_sec == opened.st_mtimespec.tv_sec,
          after.st_mtimespec.tv_nsec == opened.st_mtimespec.tv_nsec, after.st_mode == opened.st_mode, after.st_nlink == 1
        else { return changed("\(shown) changed while Ardia read it") }
        let mode = opened.st_mode & 0o111 != 0 ? "755" : "644"
        lines.append((path, Data("f \(mode) \(digest) ".utf8) + Data(path) + Data("\n".utf8)))
      case S_IFLNK:
        return changed("\(shown) is a link; a plugin's programs may not contain links")
      default:
        return changed("\(shown) isn't a file or a folder")
      }
    }
    return nil
  }

  private static func fileDigest(_ fd: Int32, budget: PayloadBudget) -> Result<String, FolderRefusal> {
    var hasher = SHA256()
    var chunk = [UInt8](repeating: 0, count: 256 << 10)
    while true {
      let got = chunk.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
      if got < 0 && errno == EINTR { continue }
      if got < 0 { return .failure(FolderRefusal(reason: "", cause: .io)) }
      if got == 0 { break }
      if let problem = budget.charge(bytes: Int64(got)) { return .failure(problem) }
      chunk.withUnsafeBytes { hasher.update(bufferPointer: UnsafeRawBufferPointer(rebasing: $0.prefix(got))) }
    }
    return .success(hasher.finalize().map { String(format: "%02x", $0) }.joined())
  }
}
