import Darwin
import Foundation
import Security

struct PrivateBundleCopy {
  enum Failure: Error, Equatable {
    case folder(Int32)
    case notPrivate
    case staging(Int32)
    case clone(Int32)
    case notABundle
    case noExecutable
  }

  static let verifyFlags = SecCSFlags(rawValue: kSecCSCheckNestedCode | kSecCSCheckAllArchitectures | kSecCSRestrictSymlinks | kSecCSStrictValidate)
  static let liveFlags = SecCSFlags(rawValue: kSecCSStrictValidate)
  static let sliceFlags = SecCSFlags(rawValue: kSecCSDoNotValidateResources | kSecCSRestrictSymlinks | kSecCSStrictValidate)
  static let fatMagic: UInt32 = 0xcafe_babe
  static let fatMagic64: UInt32 = 0xcafe_babf
  static let mostSlices = 64
  static let folderPrefix = "ardia-prewarm."
  static let abandonedAfter: TimeInterval = 3600
  static let largestInfoPlist = 4 << 20

  let folder: URL
  let bundle: URL
  let executable: URL

  static func make(of source: URL, under root: URL? = nil, in parent: URL = FileManager.default.temporaryDirectory) throws -> PrivateBundleCopy {
    let staging = try openStagingFolder(of: source, under: root ?? source.deletingLastPathComponent())
    defer { close(staging) }
    let folder = try privateFolder(in: parent)
    do {
      let bundle = folder.appendingPathComponent(source.lastPathComponent, isDirectory: true)
      guard clonefileat(staging, source.lastPathComponent, AT_FDCWD, bundle.path, UInt32(CLONE_NOFOLLOW | CLONE_NOOWNERCOPY)) == 0 else {
        throw Failure.clone(errno)
      }
      guard kind(bundle.path) == S_IFDIR else { throw Failure.notABundle }
      return PrivateBundleCopy(folder: folder, bundle: bundle, executable: try executable(in: bundle))
    } catch {
      remove(folder)
      throw error
    }
  }

  static func openStagingFolder(of source: URL, under root: URL) throws -> Int32 {
    let rootParts = root.pathComponents
    let sourceParts = source.pathComponents
    guard rootParts.first == "/", sourceParts.count > rootParts.count, Array(sourceParts.prefix(rootParts.count)) == rootParts,
      let name = sourceParts.last, isPlainName(name)
    else { throw Failure.staging(EINVAL) }
    return try openFolder(along: Array(sourceParts.dropFirst().dropLast()))
  }

  static func openFolder(along parts: [String]) throws -> Int32 {
    var folder = open("/", O_RDONLY | O_DIRECTORY | O_CLOEXEC)
    guard folder >= 0 else { throw Failure.staging(errno) }
    for part in parts {
      guard isPlainName(part) else {
        close(folder)
        throw Failure.staging(EINVAL)
      }
      let next = openat(folder, part, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
      let failure = errno
      close(folder)
      guard next >= 0 else { throw Failure.staging(failure) }
      folder = next
    }
    return folder
  }

  static func isRealFolder(_ url: URL) -> Bool {
    let parts = url.pathComponents
    guard parts.first == "/", let folder = try? openFolder(along: Array(parts.dropFirst())) else { return false }
    close(folder)
    return true
  }

  static func realFolder(_ url: URL) -> URL? {
    realPath(url.path).map { URL(fileURLWithPath: $0, isDirectory: true) }
  }

  static func privateFolder(in parent: URL) throws -> URL {
    var template = Array(parent.appendingPathComponent("\(folderPrefix)\(getpid()).XXXXXX").path.utf8CString)
    guard let made = template.withUnsafeMutableBufferPointer({ mkdtemp($0.baseAddress!) }) else { throw Failure.folder(errno) }
    let folder = URL(fileURLWithPath: String(cString: made), isDirectory: true)
    guard isPrivate(folder) else {
      rmdir(folder.path)
      throw Failure.notPrivate
    }
    return folder
  }

  static func isPrivate(_ folder: URL) -> Bool {
    var info = stat()
    return lstat(folder.path, &info) == 0 && (info.st_mode & S_IFMT) == S_IFDIR && info.st_uid == geteuid() && (info.st_mode & 0o777) == 0o700
  }

  static func info(of bundle: URL) throws -> [String: Any] {
    let bundleFolder = open(bundle.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard bundleFolder >= 0 else { throw Failure.notABundle }
    defer { close(bundleFolder) }
    let contents = openat(bundleFolder, "Contents", O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard contents >= 0 else { throw Failure.noExecutable }
    defer { close(contents) }
    guard kind(at: contents, "MacOS") == S_IFDIR else { throw Failure.noExecutable }
    let plist = openat(contents, "Info.plist", O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
    guard plist >= 0 else { throw Failure.noExecutable }
    let reading = FileHandle(fileDescriptor: plist, closeOnDealloc: true)
    var status = stat()
    guard fstat(plist, &status) == 0, (status.st_mode & S_IFMT) == S_IFREG, status.st_size <= largestInfoPlist,
      let data = try? reading.read(upToCount: largestInfoPlist + 1), data.count <= largestInfoPlist,
      let info = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any]
    else { throw Failure.noExecutable }
    return info
  }

  static func executable(in bundle: URL) throws -> URL {
    guard let name = try info(of: bundle)["CFBundleExecutable"] as? String, isPlainName(name) else { throw Failure.noExecutable }
    let macOS = bundle.appendingPathComponent("Contents/MacOS", isDirectory: true)
    let executable = macOS.appendingPathComponent(name)
    guard kind(executable.path) == S_IFREG, access(executable.path, X_OK) == 0 else { throw Failure.noExecutable }
    return executable
  }

  var version: String? {
    (try? Self.info(of: bundle))?["CFBundleVersion"] as? String
  }

  func verifiedCdhashes(_ requirement: SecRequirement) -> Set<Data>? {
    Self.verifiedCdhashes(of: bundle, executable: executable, requirement)
  }

  func satisfies(_ requirement: SecRequirement) -> Bool {
    verifiedCdhashes(requirement) != nil
  }

  static func verifiedCdhashes(of path: URL, executable: URL, _ requirement: SecRequirement) -> Set<Data>? {
    var code: SecStaticCode?
    guard SecStaticCodeCreateWithPath(path as CFURL, [], &code) == errSecSuccess, let code,
      SecStaticCodeCheckValidity(code, verifyFlags, requirement) == errSecSuccess,
      let offsets = sliceOffsets(of: executable)
    else { return nil }
    var hashes = Set<Data>()
    for offset in offsets {
      let attributes = offset.map { [kSecCodeAttributeUniversalFileOffset: NSNumber(value: $0)] } ?? [:]
      var slice: SecStaticCode?
      guard SecStaticCodeCreateWithPathAndAttributes(path as CFURL, [], attributes as CFDictionary, &slice) == errSecSuccess, let slice,
        SecStaticCodeCheckValidity(slice, sliceFlags, requirement) == errSecSuccess,
        let hash = cdhash(slice, [])
      else { return nil }
      hashes.insert(hash)
    }
    return hashes.isEmpty ? nil : hashes
  }

  static func sliceOffsets(of executable: URL) -> [UInt64?]? {
    let file = open(executable.path, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC)
    guard file >= 0 else { return nil }
    defer { close(file) }
    var status = stat()
    var header = [UInt8](repeating: 0, count: 8)
    guard fstat(file, &status) == 0, (status.st_mode & S_IFMT) == S_IFREG, pread(file, &header, header.count, 0) == header.count else { return nil }
    let magic = bigEndian(header, at: 0)
    guard magic == fatMagic || magic == fatMagic64 else { return [nil] }
    let count = Int(bigEndian(header, at: 4))
    let entrySize = magic == fatMagic64 ? 32 : 20
    guard count > 0, count <= mostSlices else { return nil }
    var table = [UInt8](repeating: 0, count: count * entrySize)
    guard pread(file, &table, table.count, off_t(header.count)) == table.count else { return nil }
    return (0..<count).map { index in
      let entry = index * entrySize
      guard magic == fatMagic64 else { return UInt64(bigEndian(table, at: entry + 8)) }
      return UInt64(bigEndian(table, at: entry + 8)) << 32 | UInt64(bigEndian(table, at: entry + 12))
    }
  }

  func admits(_ pid: pid_t, _ requirement: SecRequirement, expecting verified: Set<Data>) -> Bool {
    Self.admits(pid, requirement, expecting: verified, launchedFrom: [bundle, executable], recheck: bundle, executable: executable)
  }

  static func admits(_ pid: pid_t, _ requirement: SecRequirement, expecting verified: Set<Data>, launchedFrom expected: [URL],
                     recheck onDisk: URL, executable: URL) -> Bool {
    var guest: SecCode?
    guard !verified.isEmpty,
      SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: pid] as CFDictionary, [], &guest) == errSecSuccess, let guest,
      SecCodeCheckValidity(guest, liveFlags, requirement) == errSecSuccess,
      let running = cdhash(unsafeBitCast(guest, to: SecStaticCode.self), SecCSFlags(rawValue: kSecCSDynamicInformation)),
      verified.contains(running)
    else { return false }
    var launchedCode: SecStaticCode?
    var path: CFURL?
    guard SecCodeCopyStaticCode(guest, [], &launchedCode) == errSecSuccess, let launchedCode,
      SecCodeCopyPath(launchedCode, [], &path) == errSecSuccess, let launched = (path as URL?).flatMap({ realPath($0.path) }),
      expected.compactMap({ realPath($0.path) }).contains(launched)
    else { return false }
    return verifiedCdhashes(of: onDisk, executable: executable, requirement) == verified
  }

  func remove() {
    Self.remove(folder)
  }

  static func remove(_ folder: URL) {
    if (try? FileManager.default.removeItem(at: folder)) != nil { return }
    if let walk = FileManager.default.enumerator(atPath: folder.path) {
      chmod(folder.path, 0o700)
      for case let path as String in walk where kind(folder.appendingPathComponent(path).path) == S_IFDIR {
        chmod(folder.appendingPathComponent(path).path, 0o700)
      }
    }
    try? FileManager.default.removeItem(at: folder)
  }

  static func abandonedFolders(in parent: URL = FileManager.default.temporaryDirectory, now: Date = Date(),
                               isAlive: (pid_t) -> Bool = processIsAlive) -> [URL] {
    guard let names = try? FileManager.default.contentsOfDirectory(atPath: parent.path) else { return [] }
    return names.sorted().compactMap { name in
      guard name.hasPrefix(folderPrefix) else { return nil }
      let folder = parent.appendingPathComponent(name, isDirectory: true)
      var info = stat()
      guard lstat(folder.path, &info) == 0, (info.st_mode & S_IFMT) == S_IFDIR, info.st_uid == geteuid() else { return nil }
      if let owner = owner(ofFolderNamed: name) { return owner != getpid() && !isAlive(owner) ? folder : nil }
      let age = now.timeIntervalSince1970 - TimeInterval(info.st_mtimespec.tv_sec)
      return age > abandonedAfter ? folder : nil
    }
  }

  static func owner(ofFolderNamed name: String) -> pid_t? {
    guard name.hasPrefix(folderPrefix) else { return nil }
    let parts = name.dropFirst(folderPrefix.count).split(separator: ".", omittingEmptySubsequences: false)
    guard parts.count == 2, let pid = pid_t(parts[0]), pid > 0 else { return nil }
    return pid
  }

  static func processIsAlive(_ pid: pid_t) -> Bool {
    kill(pid, 0) == 0 || errno == EPERM
  }

  private static func cdhash(_ code: SecStaticCode, _ flags: SecCSFlags) -> Data? {
    var info: CFDictionary?
    guard SecCodeCopySigningInformation(code, flags, &info) == errSecSuccess,
      let hash = (info as? [String: Any])?[kSecCodeInfoUnique as String] as? Data, !hash.isEmpty
    else { return nil }
    return hash
  }

  private static func bigEndian(_ bytes: [UInt8], at index: Int) -> UInt32 {
    bytes[index..<index + 4].reduce(0) { $0 << 8 | UInt32($1) }
  }

  private static func realPath(_ path: String) -> String? {
    guard let resolved = realpath(path, nil) else { return nil }
    defer { free(resolved) }
    return String(cString: resolved)
  }

  private static func isPlainName(_ name: String) -> Bool {
    !name.isEmpty && !name.contains("/") && name != "." && name != ".." && !name.utf8.contains(0)
  }

  private static func kind(at folder: Int32, _ name: String) -> mode_t? {
    var info = stat()
    return fstatat(folder, name, &info, AT_SYMLINK_NOFOLLOW) == 0 ? info.st_mode & S_IFMT : nil
  }

  private static func kind(_ path: String) -> mode_t? {
    var info = stat()
    return lstat(path, &info) == 0 ? info.st_mode & S_IFMT : nil
  }
}
