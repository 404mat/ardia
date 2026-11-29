import CryptoKit
import Darwin
import Foundation

extension PluginPrograms {
  static let maxDepth = 64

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

  static func entryNames(_ folder: Int32) -> [[UInt8]]? {
    let listing = dup(folder)
    guard listing >= 0, let directory = fdopendir(listing) else {
      if listing >= 0 { close(listing) }
      return nil
    }
    defer { closedir(directory) }
    rewinddir(directory)
    var names: [[UInt8]] = []
    while let entry = readdir(directory) {
      let name = withUnsafeBytes(of: entry.pointee.d_name) { Array($0.prefix(Int(entry.pointee.d_namlen))) }
      if name != [0x2E] && name != [0x2E, 0x2E] { names.append(name) }
    }
    return names
  }

  enum ReservedNames {
    case skip
    case refuse
    case keep
  }

  static func payloadDigest(_ root: String, keepingCaches: Bool = false, skippingReserved: Bool = true) -> String? {
    let fd = open(root, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard fd >= 0 else { return nil }
    defer { close(fd) }
    return try? payloadDigest(folder: fd, keepingCaches: keepingCaches, reserved: skippingReserved ? .skip : .keep).get()
  }

  static func sourcePayloadDigest(_ folder: OpenedFolder) -> Result<String, FolderRefusal> {
    payloadDigest(folder: folder.fd, keepingCaches: false, reserved: .refuse)
  }

  static func payloadDigest(folder: Int32, keepingCaches: Bool, reserved names: ReservedNames) -> Result<String, FolderRefusal> {
    var lines: [([UInt8], Data)] = []
    if let problem = payloadLines(folder, relative: [], keepingCaches: keepingCaches, reserved: names, depth: 0, into: &lines) {
      return .failure(FolderRefusal(reason: problem, cause: .mismatch))
    }
    var listing = Data()
    for (_, line) in lines.sorted(by: { $0.0.lexicographicallyPrecedes($1.0) }) { listing.append(line) }
    return .success(SHA256.hash(data: listing).map { String(format: "%02x", $0) }.joined())
  }

  private static func payloadLines(
    _ folder: Int32, relative: [UInt8], keepingCaches: Bool, reserved names: ReservedNames, depth: Int, into lines: inout [([UInt8], Data)]
  ) -> String? {
    let place = relative.isEmpty ? "its folder" : String(decoding: relative, as: UTF8.self)
    guard depth < maxDepth else { return "\(place) is nested too deeply" }
    guard let entries = entryNames(folder) else { return "\(place) couldn't be read" }
    for bytes in entries {
      guard !bytes.isEmpty, !bytes.contains(0x2F), !bytes.contains(0), let name = String(validatingUTF8: bytes.map { CChar(bitPattern: $0) } + [0]) else {
        return "a name in \(place) isn't a plain file name"
      }
      if name.unicodeScalars.contains(where: { $0.value < 0x20 || $0.value == 0x7f }) { return "a name in \(place) has control characters" }
      let path = relative.isEmpty ? bytes : relative + [0x2F] + bytes
      let shown = String(decoding: path, as: UTF8.self)
      if relative.isEmpty {
        switch names {
        case .skip where runtimeNames.contains(name): continue
        case .refuse where isReserved(name): return "\(shown) is reserved for Ardia"
        default: break
        }
      }
      var info = stat()
      guard fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0 else { return "\(shown) couldn't be read" }
      switch info.st_mode & S_IFMT {
      case S_IFDIR:
        if name == caches && !keepingCaches { continue }
        let child = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard child >= 0 else { return "\(shown) couldn't be read" }
        defer { close(child) }
        var opened = stat()
        guard fstat(child, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFDIR, opened.st_dev == info.st_dev, opened.st_ino == info.st_ino else {
          return "\(shown) changed while Ardia read it"
        }
        lines.append((path, Data("d ".utf8) + Data(path) + Data("\n".utf8)))
        if let problem = payloadLines(child, relative: path, keepingCaches: keepingCaches, reserved: names, depth: depth + 1, into: &lines) { return problem }
      case S_IFREG:
        let file = openat(folder, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard file >= 0 else { return "\(shown) couldn't be read" }
        defer { close(file) }
        var opened = stat()
        guard fstat(file, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFREG, opened.st_dev == info.st_dev, opened.st_ino == info.st_ino else {
          return "\(shown) changed while Ardia read it"
        }
        guard opened.st_nlink == 1 else { return "\(shown) is a hard link; a plugin's programs may not contain links" }
        guard let digest = fileDigest(file) else { return "\(shown) couldn't be read" }
        var after = stat()
        guard fstat(file, &after) == 0, after.st_size == opened.st_size, after.st_mtimespec.tv_sec == opened.st_mtimespec.tv_sec,
          after.st_mtimespec.tv_nsec == opened.st_mtimespec.tv_nsec, after.st_mode == opened.st_mode, after.st_nlink == 1
        else { return "\(shown) changed while Ardia read it" }
        let mode = opened.st_mode & 0o111 != 0 ? "755" : "644"
        lines.append((path, Data("f \(mode) \(digest) ".utf8) + Data(path) + Data("\n".utf8)))
      case S_IFLNK:
        return "\(shown) is a link; a plugin's programs may not contain links"
      default:
        return "\(shown) isn't a file or a folder"
      }
    }
    return nil
  }

  private static func fileDigest(_ fd: Int32) -> String? {
    var hasher = SHA256()
    var chunk = [UInt8](repeating: 0, count: 256 << 10)
    while true {
      let got = chunk.withUnsafeMutableBytes { Darwin.read(fd, $0.baseAddress, $0.count) }
      if got < 0 && errno == EINTR { continue }
      if got < 0 { return nil }
      if got == 0 { break }
      chunk.withUnsafeBytes { hasher.update(bufferPointer: UnsafeRawBufferPointer(rebasing: $0.prefix(got))) }
    }
    return hasher.finalize().map { String(format: "%02x", $0) }.joined()
  }
}
