import AppKit
import CryptoKit

enum BundleIcon {
  static let writtenKey = "ACAppIconWritten"
  static let chosenKey = "ACAppIconChosen"
  static let customIconFile = "Icon\r"
  static let writtenLimit = 32

  enum Disk: Equatable {
    case none
    case ours(String)
    case foreign
  }

  enum Step: Equatable {
    case keep
    case write
    case clear
  }

  static func step(shown: String, disk: Disk, chosen: Bool) -> Step {
    switch (shown, disk) {
    case ("default", .ours): return .clear
    case ("default", _): return .keep
    case (_, .ours(let id)): return id == shown ? .keep : .write
    case (_, .none): return .write
    case (_, .foreign): return chosen ? .write : .keep
    }
  }

  static func state(shown: String, disk: Disk) -> String {
    switch (shown, disk) {
    case ("default", .ours): return "missing"
    case (_, .foreign): return "other"
    case ("default", _): return "default"
    case (_, .ours(let id)): return id == shown ? "picked" : "missing"
    case (_, .none): return "missing"
    }
  }

  static func hasCustomIcon(atBundle path: String) -> Bool {
    FileManager.default.fileExists(atPath: (path as NSString).appendingPathComponent(customIconFile))
  }

  private enum Fork {
    case absent
    case unreadable
    case icon(String)
  }

  private static func fork(atBundle path: String) -> Fork {
    let file = (path as NSString).appendingPathComponent(customIconFile)
    guard FileManager.default.fileExists(atPath: file) else { return .absent }
    let fork: Data
    do {
      fork = try Data(contentsOf: URL(fileURLWithPath: file + "/..namedfork/rsrc"))
    } catch CocoaError.fileReadNoSuchFile {
      return .absent
    } catch {
      return .unreadable
    }
    guard !fork.isEmpty else { return .absent }
    return .icon(SHA256.hash(data: fork).map { String(format: "%02x", $0) }.joined())
  }

  static func fingerprint(atBundle path: String) -> String? {
    guard case .icon(let fingerprint) = fork(atBundle: path) else { return nil }
    return fingerprint
  }

  static func disk(atBundle path: String, in defaults: UserDefaults) -> Disk {
    switch fork(atBundle: path) {
    case .absent: return .none
    case .unreadable: return .foreign
    case .icon(let current): return written(in: defaults)[current].map { .ours($0) } ?? .foreign
    }
  }

  private static func writes(in defaults: UserDefaults) -> [[String]] {
    ((defaults.array(forKey: writtenKey) as? [[String]]) ?? []).filter { $0.count == 2 }
  }

  static func written(in defaults: UserDefaults) -> [String: String] {
    Dictionary(writes(in: defaults).map { ($0[0], $0[1]) }, uniquingKeysWith: { _, newest in newest })
  }

  static func chosenKey(atBundle path: String) -> String { "\(chosenKey):\(path)" }

  static func chosen(atBundle path: String, in defaults: UserDefaults) -> String? { defaults.string(forKey: chosenKey(atBundle: path)) }

  static func choose(_ id: String?, atBundle path: String, in defaults: UserDefaults) {
    if let id { defaults.set(id, forKey: chosenKey(atBundle: path)) } else { defaults.removeObject(forKey: chosenKey(atBundle: path)) }
  }

  static func remember(_ fingerprint: String, as id: String, in defaults: UserDefaults) {
    let kept = writes(in: defaults).filter { $0[0] != fingerprint } + [[fingerprint, id]]
    defaults.set(Array(kept.suffix(writtenLimit)), forKey: writtenKey)
  }
}

final class BundleIconWriter {
  typealias SetIcon = (NSImage?, String) -> Bool
  typealias Writable = (String) -> Bool

  let path: String
  let defaults: UserDefaults
  private let setIcon: SetIcon
  private let writable: Writable
  private let queue = DispatchQueue(label: "com.ardia.bundle-icon", qos: .utility)
  private let lock = NSLock()
  private var latest = 0

  init(
    path: String, defaults: UserDefaults, setIcon: @escaping SetIcon = { NSWorkspace.shared.setIcon($0, forFile: $1, options: []) },
    writable: @escaping Writable = { FileManager.default.isWritableFile(atPath: $0) }
  ) {
    self.path = path
    self.defaults = defaults
    self.setIcon = setIcon
    self.writable = writable
  }

  func state(shown: String, answer: @escaping (String) -> Void) {
    queue.async { [self] in answer(BundleIcon.state(shown: shown, disk: BundleIcon.disk(atBundle: path, in: defaults))) }
  }

  func sync(shown: String, image: @escaping () -> NSImage?, picked: String? = nil, done: ((BundleIcon.Step, Bool) -> Void)? = nil) {
    lock.lock()
    latest += 1
    if let picked { BundleIcon.choose(picked, atBundle: path, in: defaults) }
    let ticket = latest
    lock.unlock()
    queue.async { [self] in
      guard let pick = claim(ticket) else { return }
      let step = BundleIcon.step(shown: shown, disk: BundleIcon.disk(atBundle: path, in: defaults), chosen: pick == shown)
      let canWrite = step == .keep || writable(path)
      let ok: Bool
      switch step {
      case .keep:
        ok = true
      case .write:
        ok = canWrite && (image().map { setIcon($0, path) } ?? false)
        if ok, let written = BundleIcon.fingerprint(atBundle: path) { BundleIcon.remember(written, as: shown, in: defaults) }
      case .clear:
        ok = canWrite && setIcon(nil, path)
      }
      if !ok, canWrite { NSLog("Ardia: couldn't \(step == .clear ? "remove" : "set") the \(shown) app icon on \(path); Finder keeps the one it shows") }
      if ok, pick == shown { landed(shown, ticket: ticket) }
      done?(step, ok)
    }
  }

  private func claim(_ ticket: Int) -> String?? {
    lock.lock()
    defer { lock.unlock() }
    guard ticket == latest else { return nil }
    return .some(BundleIcon.chosen(atBundle: path, in: defaults))
  }

  private func landed(_ pick: String, ticket: Int) {
    lock.lock()
    defer { lock.unlock() }
    guard ticket == latest else { return }
    if BundleIcon.chosen(atBundle: path, in: defaults) == pick { BundleIcon.choose(nil, atBundle: path, in: defaults) }
  }
}
