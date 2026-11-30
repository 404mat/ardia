import Darwin
import Foundation

extension PluginPrograms {
  static func copyTree(from source: Int32, to destination: Int32, relative: String, cloning: Bool = true, budget: PayloadBudget = PayloadBudget(), depth: Int = 0) -> FolderRefusal? {
    let place = relative.isEmpty ? "its folder" : relative
    let changed = { (reason: String) in FolderRefusal(reason: reason, cause: .mismatch) }
    let failed = { (reason: String) in FolderRefusal(reason: "\(reason) (\(String(cString: strerror(errno))))", cause: FailureCause(errno: errno)) }
    if let problem = budget.tooDeep(depth, place) { return problem }
    guard let entries = entryNames(source, upTo: budget.entriesLeft) else { return failed("\(place) couldn't be read") }
    if let problem = budget.charge(entries: entries.count) { return problem }
    var names: [String] = []
    for bytes in entries {
      guard let name = plainName(bytes) else { return changed("a name in \(place) isn't a plain file name") }
      names.append(name)
    }
    for name in names.sorted() {
      let shown = relative.isEmpty ? name : "\(relative)/\(name)"
      if hasControlCharacters(name) { return changed("a name in \(place) has control characters") }
      if relative.isEmpty && isReserved(name) { return changed("\(shown) is reserved for Ardia") }
      var info = stat()
      guard fstatat(source, name, &info, AT_SYMLINK_NOFOLLOW) == 0 else { return failed("\(shown) couldn't be read") }
      if name == caches && (info.st_mode & S_IFMT) == S_IFDIR { continue }
      switch info.st_mode & S_IFMT {
      case S_IFDIR:
        let child = openat(source, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard child >= 0 else { return failed("\(shown) couldn't be read") }
        defer { close(child) }
        var opened = stat()
        guard fstat(child, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFDIR, opened.st_ino == info.st_ino, opened.st_dev == info.st_dev else { return changed("\(shown) changed while it was copied") }
        guard mkdirat(destination, name, 0o755) == 0 else { return failed("\(shown) couldn't be copied") }
        let made = openat(destination, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard made >= 0 else { return failed("\(shown) couldn't be copied") }
        defer { close(made) }
        if let problem = copyTree(from: child, to: made, relative: shown, cloning: cloning, budget: budget, depth: depth + 1) { return problem }
      case S_IFREG:
        let file = openat(source, name, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
        guard file >= 0 else { return failed("\(shown) couldn't be read") }
        defer { close(file) }
        var opened = stat()
        guard fstat(file, &opened) == 0, (opened.st_mode & S_IFMT) == S_IFREG, opened.st_ino == info.st_ino, opened.st_dev == info.st_dev else { return changed("\(shown) changed while it was copied") }
        guard opened.st_nlink == 1 else { return changed("\(shown) is a hard link; a plugin's programs may not contain links") }
        let mode = mode_t(opened.st_mode & 0o755)
        if let problem = copyFile(file, size: Int64(opened.st_size), into: destination, named: name, shown: shown, cloning: cloning, budget: budget) { return problem }
        guard fchmodat(destination, name, mode, AT_SYMLINK_NOFOLLOW) == 0 else { return failed("\(shown) couldn't be copied") }
      case S_IFLNK:
        return changed("\(shown) is a link; a plugin's programs may not contain links")
      default:
        return changed("\(shown) isn't a file or a folder")
      }
    }
    return nil
  }

  private static func copyFile(_ file: Int32, size: Int64, into destination: Int32, named name: String, shown: String, cloning: Bool, budget: PayloadBudget) -> FolderRefusal? {
    let failed = { (reason: String) in FolderRefusal(reason: "\(shown) \(reason) (\(String(cString: strerror(errno))))", cause: FailureCause(errno: errno)) }
    if cloning, budget.charge(bytes: size) == nil, fclonefileat(file, destination, name, UInt32(CLONE_NOOWNERCOPY)) == 0 {
      guard fchmodat(destination, name, 0o600, AT_SYMLINK_NOFOLLOW) == 0 else { return failed("couldn't be copied") }
      let out = openat(destination, name, O_RDONLY | O_NOFOLLOW | O_CLOEXEC)
      guard out >= 0 else { return failed("couldn't be copied") }
      defer { close(out) }
      var cloned = stat()
      guard fstat(out, &cloned) == 0, (cloned.st_mode & S_IFMT) == S_IFREG, cloned.st_nlink == 1 else { return failed("couldn't be copied") }
      if let problem = budget.charge(bytes: Int64(cloned.st_size) - size) { return problem }
      guard dataForkOnly(out) else { return failed("couldn't be copied without its extended attributes") }
      return nil
    }
    if cloning { budget.refund(bytes: size) }
    if let problem = budget.expired() { return problem }
    let out = openat(destination, name, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, 0o600)
    guard out >= 0 else { return failed("couldn't be copied") }
    defer { close(out) }
    guard lseek(file, 0, SEEK_SET) == 0 else { return failed("couldn't be read") }
    var chunk = [UInt8](repeating: 0, count: 256 << 10)
    while true {
      let got = chunk.withUnsafeMutableBytes { Darwin.read(file, $0.baseAddress, $0.count) }
      if got < 0 && errno == EINTR { continue }
      if got < 0 { return failed("couldn't be read") }
      if got == 0 { return nil }
      if let problem = budget.charge(bytes: Int64(got)) { return problem }
      var written = 0
      while written < got {
        let put = chunk.withUnsafeBytes { Darwin.write(out, $0.baseAddress! + written, got - written) }
        if put < 0 && errno == EINTR { continue }
        if put <= 0 { return failed("couldn't be copied") }
        written += put
      }
    }
  }

  static let systemAttributes: Set<String> = ["com.apple.decmpfs", "com.apple.provenance"]

  static func extendedAttributes(_ fd: Int32) -> [String]? {
    for _ in 0..<4 {
      let size = flistxattr(fd, nil, 0, XATTR_SHOWCOMPRESSION)
      if size == 0 { return [] }
      guard size > 0 else { return nil }
      var names = [UInt8](repeating: 0, count: size)
      let got = names.withUnsafeMutableBufferPointer { flistxattr(fd, UnsafeMutableRawPointer($0.baseAddress!).assumingMemoryBound(to: CChar.self), size, XATTR_SHOWCOMPRESSION) }
      guard got >= 0 else { continue }
      return names.prefix(got).split(separator: 0).map { String(decoding: $0, as: UTF8.self) }
    }
    return nil
  }

  static func dataForkOnly(_ fd: Int32) -> Bool {
    guard fchflags(fd, 0) == 0 else { return false }
    if let empty = acl_init(0) {
      defer { acl_free(UnsafeMutableRawPointer(empty)) }
      if acl_set_fd_np(fd, empty, ACL_TYPE_EXTENDED) != 0 && errno != ENOENT && errno != ENOTSUP { return false }
    }
    guard let names = extendedAttributes(fd) else { return false }
    for name in names where !systemAttributes.contains(name) {
      guard fremovexattr(fd, name, XATTR_SHOWCOMPRESSION) == 0 || errno == ENOATTR else { return false }
    }
    return extendedAttributes(fd)?.allSatisfy(systemAttributes.contains) ?? false
  }

  static func checkTree(_ folder: Int32, relative: String = "", depth: Int = 0) -> String? {
    guard depth < maxDepth else { return "\(relative) is nested too deeply" }
    guard let entries = entryNames(folder) else { return "\(relative.isEmpty ? "its copy" : relative) couldn't be read" }
    for bytes in entries {
      guard let name = plainName(bytes) else { return "a name in \(relative.isEmpty ? "its copy" : relative) isn't a plain file name" }
      let shown = relative.isEmpty ? name : "\(relative)/\(name)"
      if relative.isEmpty && runtimeNames.contains(name) { continue }
      var info = stat()
      guard fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0 else { return "\(shown) couldn't be read" }
      switch info.st_mode & S_IFMT {
      case S_IFDIR:
        let child = openat(folder, name, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
        guard child >= 0 else { return "\(shown) couldn't be read" }
        defer { close(child) }
        if let problem = checkTree(child, relative: shown, depth: depth + 1) { return problem }
      case S_IFREG:
        if info.st_nlink != 1 || info.st_mode & 0o7022 != 0 { return "\(shown) isn't as Ardia copied it" }
      default:
        return "\(shown) isn't a file or a folder"
      }
    }
    return nil
  }
}
