import ArdiaCore
import ExpoModulesCore
import Foundation
import Security

public class ControlConsentModule: Module, ControlConsentNative {
  static let book: ControlConsentBook = {
    let config = LaunchConfig.shared
    if config.testInstance, let directory = config.dataDirectory {
      return ControlConsentBook(store: FileConsentStore(directory: URL(fileURLWithPath: directory, isDirectory: true)))
    }
    let bundle = Bundle.main.bundleIdentifier ?? "com.ardia.browser"
    let scope = config.dataDirectory.map { URL(fileURLWithPath: $0, isDirectory: true).standardizedFileURL.path } ?? "default"
    return ControlConsentBook(store: KeychainConsentStore(account: "\(bundle):\(scope)", dataProtection: holdsKeychainGroups()))
  }()

  static func read() -> [String: Any] { book.read() }

  static func write(_ grant: [String: Any]) -> [String: Any] { book.write(grant) }

  public func definition() -> ModuleDefinition {
    Name(Self.moduleName)

    Self.readFunction

    Self.writeFunction
  }

  private static func holdsKeychainGroups() -> Bool {
    guard let task = SecTaskCreateFromSelf(nil),
      let groups = SecTaskCopyValueForEntitlement(task, "keychain-access-groups" as CFString, nil) as? [String] else { return false }
    return !groups.isEmpty
  }
}
