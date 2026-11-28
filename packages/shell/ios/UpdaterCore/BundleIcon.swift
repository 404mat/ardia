import AppKit
import CryptoKit

enum BundleIcon {
  static let writtenKey = "ACAppIconWritten"
  static let writingKey = "ACAppIconWriting"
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

  static func fingerprint(atBundle path: String) -> String? {
    let file = (path as NSString).appendingPathComponent(customIconFile)
    guard FileManager.default.fileExists(atPath: file) else { return nil }
    let fork = FileManager.default.contents(atPath: file + "/..namedfork/rsrc") ?? Data()
    return SHA256.hash(data: fork).map { String(format: "%02x", $0) }.joined()
  }

  static func disk(atBundle path: String, in defaults: UserDefaults) -> Disk {
    guard let current = fingerprint(atBundle: path) else { return .none }
    if let id = written(in: defaults)[current] { return .ours(id) }
    guard let interrupted = defaults.string(forKey: writingKey) else { return .foreign }
    remember(current, as: interrupted, in: defaults)
    defaults.removeObject(forKey: writingKey)
    return .ours(interrupted)
  }

  static func written(in defaults: UserDefaults) -> [String: String] {
    (defaults.dictionary(forKey: writtenKey) as? [String: String]) ?? [:]
  }

  static func remember(_ fingerprint: String, as id: String, in defaults: UserDefaults) {
    var all = written(in: defaults)
    if all.count >= writtenLimit { all = [:] }
    all[fingerprint] = id
    defaults.set(all, forKey: writtenKey)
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
  private var pendingChosen = false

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

  func sync(shown: String, image: @escaping () -> NSImage?, chosen: Bool, done: ((BundleIcon.Step, Bool) -> Void)? = nil) {
    lock.lock()
    latest += 1
    pendingChosen = pendingChosen || chosen
    let ticket = latest
    lock.unlock()
    queue.async { [self] in
      guard let chosen = claim(ticket) else { return }
      let step = BundleIcon.step(shown: shown, disk: BundleIcon.disk(atBundle: path, in: defaults), chosen: chosen)
      let canWrite = step == .keep || writable(path)
      let ok: Bool
      switch step {
      case .keep:
        ok = true
      case .write:
        if canWrite { defaults.set(shown, forKey: BundleIcon.writingKey) }
        ok = canWrite && (image().map { setIcon($0, path) } ?? false)
        if ok, let written = BundleIcon.fingerprint(atBundle: path) { BundleIcon.remember(written, as: shown, in: defaults) }
        defaults.removeObject(forKey: BundleIcon.writingKey)
      case .clear:
        ok = canWrite && setIcon(nil, path)
      }
      if !ok, canWrite { NSLog("Ardia: couldn't \(step == .clear ? "remove" : "set") the \(shown) app icon on \(path); Finder keeps the one it shows") }
      done?(step, ok)
    }
  }

  private func claim(_ ticket: Int) -> Bool? {
    lock.lock()
    defer { lock.unlock() }
    guard ticket == latest else { return nil }
    defer { pendingChosen = false }
    return pendingChosen
  }
}
