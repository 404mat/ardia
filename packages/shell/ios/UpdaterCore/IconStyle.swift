import Foundation

enum IconStyle {
  static let defaultsKey = "AppleIconAppearanceTheme"

  static func restylesIcons(theme: String?) -> Bool {
    guard let theme else { return false }
    return theme.hasPrefix("Tinted") || theme.hasPrefix("Clear")
  }

  static let devBundleIcon = "AppIcon-Dev"

  static func shown(saved: String, theme: String?, bundleIcon: String? = nil) -> String {
    bundleIcon == devBundleIcon || restylesIcons(theme: theme) ? "default" : saved
  }

  static var bundleIcon: String? { Bundle.main.object(forInfoDictionaryKey: "CFBundleIconName") as? String }

  static var systemTheme: String? { UserDefaults.standard.string(forKey: defaultsKey) }
}

final class IconStyleWatcher: NSObject {
  static let systemAppearanceChanged = Notification.Name("AppleInterfaceThemeChangedNotification")

  private let defaults: UserDefaults
  private let onChange: () -> Void
  private var appearanceObserver: NSObjectProtocol?

  init(_ defaults: UserDefaults = .standard, onChange: @escaping () -> Void) {
    self.defaults = defaults
    self.onChange = onChange
    super.init()
    defaults.addObserver(self, forKeyPath: IconStyle.defaultsKey, options: [], context: nil)
    appearanceObserver = DistributedNotificationCenter.default().addObserver(
      forName: Self.systemAppearanceChanged, object: nil, queue: .main) { [weak self] _ in self?.onChange() }
  }

  deinit {
    defaults.removeObserver(self, forKeyPath: IconStyle.defaultsKey)
    if let appearanceObserver { DistributedNotificationCenter.default().removeObserver(appearanceObserver) }
  }

  override func observeValue(forKeyPath keyPath: String?, of object: Any?, change: [NSKeyValueChangeKey: Any]?, context: UnsafeMutableRawPointer?) {
    DispatchQueue.main.async { [weak self] in self?.onChange() }
  }
}
