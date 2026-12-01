import Foundation

public struct AutoFillCounts: Sendable {
  public enum Field: String, CaseIterable, Sendable {
    case fillsSuggestion = "autofill_fills_suggestion"
    case fillsList = "autofill_fills_list"
    case authCancelled = "autofill_auth_cancelled"
  }

  public static let appGroup = "group.com.ardia.browser.ios"
  public static let mostPerField = 1000

  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  public static var shared: AutoFillCounts? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: appGroup).map { AutoFillCounts(directory: $0.appending(path: "AutoFillCounts", directoryHint: .isDirectory)) }
  }

  public func add(_ field: Field) {
    let manager = FileManager.default
    try? manager.createDirectory(at: directory, withIntermediateDirectories: true)
    let existing = (try? manager.contentsOfDirectory(atPath: directory.path)) ?? []
    guard existing.lazy.filter({ $0.hasPrefix(field.rawValue + ".") }).count < Self.mostPerField else { return }
    manager.createFile(atPath: directory.appending(path: "\(field.rawValue).\(UUID().uuidString)").path, contents: nil)
  }

  public func take() -> [Field: Int] {
    let manager = FileManager.default
    var counts: [Field: Int] = [:]
    for name in (try? manager.contentsOfDirectory(atPath: directory.path)) ?? [] {
      let path = directory.appending(path: name).path
      guard (try? manager.removeItem(atPath: path)) != nil else { continue }
      guard let dot = name.firstIndex(of: "."), let field = Field(rawValue: String(name[..<dot])) else { continue }
      counts[field, default: 0] = min(Self.mostPerField, counts[field, default: 0] + 1)
    }
    return counts
  }
}
