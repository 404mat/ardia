import Darwin
import Foundation
import Security

struct PrivateBundleCopy {
  enum Failure: Error, Equatable {
    case folder(Int32)
    case notPrivate
    case clone(Int32)
    case notABundle
    case noExecutable
  }

  static let verifyFlags = SecCSFlags(rawValue: kSecCSCheckNestedCode | kSecCSCheckAllArchitectures)

  let folder: URL
  let bundle: URL
  let executable: URL

  static func make(of source: URL, in parent: URL = FileManager.default.temporaryDirectory) throws -> PrivateBundleCopy {
    let folder = try privateFolder(in: parent)
    do {
      let bundle = folder.appendingPathComponent(source.lastPathComponent, isDirectory: true)
      guard clonefile(source.path, bundle.path, UInt32(CLONE_NOFOLLOW | CLONE_NOOWNERCOPY)) == 0 else { throw Failure.clone(errno) }
      guard kind(bundle.path) == S_IFDIR else { throw Failure.notABundle }
      return PrivateBundleCopy(folder: folder, bundle: bundle, executable: try executable(in: bundle))
    } catch {
      remove(folder)
      throw error
    }
  }

  static func privateFolder(in parent: URL) throws -> URL {
    var template = Array(parent.appendingPathComponent("ardia-prewarm.XXXXXX").path.utf8CString)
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

  static func executable(in bundle: URL) throws -> URL {
    let plist = bundle.appendingPathComponent("Contents/Info.plist")
    guard kind(plist.path) == S_IFREG, let data = FileManager.default.contents(atPath: plist.path),
      let info = try? PropertyListSerialization.propertyList(from: data, format: nil) as? [String: Any],
      let name = info["CFBundleExecutable"] as? String, !name.isEmpty, !name.contains("/"), name != "..", name != "."
    else { throw Failure.noExecutable }
    let macOS = bundle.appendingPathComponent("Contents/MacOS", isDirectory: true)
    guard kind(bundle.appendingPathComponent("Contents").path) == S_IFDIR, kind(macOS.path) == S_IFDIR else { throw Failure.noExecutable }
    let executable = macOS.appendingPathComponent(name)
    guard kind(executable.path) == S_IFREG, access(executable.path, X_OK) == 0 else { throw Failure.noExecutable }
    return executable
  }

  func satisfies(_ requirement: SecRequirement) -> Bool {
    var code: SecStaticCode?
    guard SecStaticCodeCreateWithPath(bundle as CFURL, [], &code) == errSecSuccess, let code else { return false }
    return SecStaticCodeCheckValidity(code, Self.verifyFlags, requirement) == errSecSuccess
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

  private static func kind(_ path: String) -> mode_t? {
    var info = stat()
    return lstat(path, &info) == 0 ? info.st_mode & S_IFMT : nil
  }
}
