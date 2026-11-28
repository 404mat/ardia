import AppKit

enum BundleIcon {
  static let stampsKey = "ACAppIconOnBundle"
  static let customIconFile = "Icon\r"

  enum Step: Equatable {
    case keep
    case write
    case clear
    case forget
  }

  static func step(shown: String, stamped: String?, onDisk: Bool) -> Step {
    if shown == "default" {
      guard stamped != nil else { return .keep }
      return onDisk ? .clear : .forget
    }
    return stamped == shown && onDisk ? .keep : .write
  }

  static func state(shown: String, stamped: String?, onDisk: Bool) -> String {
    if shown == "default" { return "default" }
    return stamped == shown && onDisk ? "picked" : "missing"
  }

  static func hasCustomIcon(atBundle path: String) -> Bool {
    FileManager.default.fileExists(atPath: (path as NSString).appendingPathComponent(customIconFile))
  }

  static func stamp(for path: String, in defaults: UserDefaults) -> String? {
    (defaults.dictionary(forKey: stampsKey) as? [String: String])?[path]
  }

  static func setStamp(_ id: String?, for path: String, in defaults: UserDefaults) {
    var stamps = (defaults.dictionary(forKey: stampsKey) as? [String: String]) ?? [:]
    stamps[path] = id
    if stamps.isEmpty {
      defaults.removeObject(forKey: stampsKey)
    } else {
      defaults.set(stamps, forKey: stampsKey)
    }
  }
}

final class BundleIconWriter {
  typealias SetIcon = (NSImage?, String) -> Bool

  let path: String
  let defaults: UserDefaults
  private let setIcon: SetIcon
  private let queue = DispatchQueue(label: "com.ardia.bundle-icon", qos: .utility)
  private let lock = NSLock()
  private var latest = 0

  init(path: String, defaults: UserDefaults, setIcon: @escaping SetIcon = { NSWorkspace.shared.setIcon($0, forFile: $1, options: []) }) {
    self.path = path
    self.defaults = defaults
    self.setIcon = setIcon
  }

  func state(shown: String) -> String {
    BundleIcon.state(shown: shown, stamped: BundleIcon.stamp(for: path, in: defaults), onDisk: BundleIcon.hasCustomIcon(atBundle: path))
  }

  func sync(shown: String, image: NSImage?, done: ((BundleIcon.Step, Bool) -> Void)? = nil) {
    lock.lock()
    latest += 1
    let ticket = latest
    lock.unlock()
    queue.async { [self] in
      guard isLatest(ticket) else { return }
      let step = BundleIcon.step(
        shown: shown, stamped: BundleIcon.stamp(for: path, in: defaults), onDisk: BundleIcon.hasCustomIcon(atBundle: path))
      let ok: Bool
      switch step {
      case .keep:
        ok = true
      case .write:
        ok = image.map { setIcon($0, path) } ?? false
        if ok { BundleIcon.setStamp(shown, for: path, in: defaults) }
      case .clear:
        ok = setIcon(nil, path)
        if ok { BundleIcon.setStamp(nil, for: path, in: defaults) }
      case .forget:
        ok = true
        BundleIcon.setStamp(nil, for: path, in: defaults)
      }
      if !ok { NSLog("Ardia: couldn't \(step == .clear ? "remove" : "set") the \(shown) app icon on \(path); Finder keeps the one it shows") }
      done?(step, ok)
    }
  }

  private func isLatest(_ ticket: Int) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return ticket == latest
  }
}
