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
  static let launchedFlags = SecCSFlags(rawValue: kSecCSDoNotValidateResources | kSecCSRestrictSymlinks | kSecCSStrictValidate)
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
    let rootParts = root.standardizedFileURL.pathComponents
    let sourceParts = source.standardizedFileURL.pathComponents
    guard sourceParts.count > rootParts.count, Array(sourceParts.prefix(rootParts.count)) == rootParts,
      let name = sourceParts.last, isPlainName(name)
    else { throw Failure.staging(EINVAL) }
    var folder = open(root.standardizedFileURL.path, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard folder >= 0 else { throw Failure.staging(errno) }
    for part in sourceParts.dropFirst(rootParts.count).dropLast() {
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

  func satisfies(_ requirement: SecRequirement) -> Bool {
    var code: SecStaticCode?
    guard SecStaticCodeCreateWithPath(bundle as CFURL, [], &code) == errSecSuccess, let code else { return false }
    return SecStaticCodeCheckValidity(code, Self.verifyFlags, requirement) == errSecSuccess
  }

  func admits(_ pid: pid_t, _ requirement: SecRequirement) -> Bool {
    Self.admits(pid, requirement, launchedFrom: [bundle, executable])
  }

  static func admits(_ pid: pid_t, _ requirement: SecRequirement, launchedFrom expected: [URL]) -> Bool {
    var guest: SecCode?
    guard SecCodeCopyGuestWithAttributes(nil, [kSecGuestAttributePid: pid] as CFDictionary, [], &guest) == errSecSuccess, let guest,
      SecCodeCheckValidity(guest, liveFlags, requirement) == errSecSuccess
    else { return false }
    var onDisk: SecStaticCode?
    guard SecCodeCopyStaticCode(guest, [], &onDisk) == errSecSuccess, let onDisk,
      SecStaticCodeCheckValidity(onDisk, launchedFlags, requirement) == errSecSuccess
    else { return false }
    var path: CFURL?
    guard SecCodeCopyPath(onDisk, [], &path) == errSecSuccess, let launched = (path as URL?).flatMap({ realPath($0.path) }),
      expected.compactMap({ realPath($0.path) }).contains(launched)
    else { return false }
    guard let running = cdhash(unsafeBitCast(guest, to: SecStaticCode.self), SecCSFlags(rawValue: kSecCSDynamicInformation)),
      let stored = cdhash(onDisk, [])
    else { return false }
    return running == stored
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
