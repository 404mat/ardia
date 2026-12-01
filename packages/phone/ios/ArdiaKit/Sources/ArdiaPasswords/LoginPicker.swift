import Foundation

public struct RequestIdentifier: Sendable, Equatable {
  public var identifier: String
  public var isURL: Bool

  public init(identifier: String, isURL: Bool) {
    self.identifier = identifier
    self.isURL = isURL
  }
}

public enum RequestedOrigin {
  public static let mostIdentifiers = 16
  public static let longestIdentifier = 2048

  public static func of(_ identifiers: [RequestIdentifier]) -> String? {
    guard !identifiers.isEmpty, identifiers.count <= mostIdentifiers, identifiers.allSatisfy(\.isURL) else { return nil }
    var origins = Set<String>()
    for request in identifiers {
      guard let origin = canonical(request.identifier) else { return nil }
      origins.insert(origin)
    }
    return origins.count == 1 ? origins.first : nil
  }

  public static func canonical(_ identifier: String) -> String? {
    guard identifier.utf8.count <= longestIdentifier, identifier.unicodeScalars.allSatisfy({ $0.value > 0x20 && $0.value < 0x7F }) else { return nil }
    guard let parts = URLComponents(string: identifier), parts.scheme?.lowercased() == "https", parts.user == nil, parts.password == nil,
          let host = parts.percentEncodedHost, !host.isEmpty, !host.contains("%")
    else { return nil }
    let port = parts.port.flatMap { $0 == 443 ? nil : $0 }
    let origin = "https://\(host.lowercased())\(port.map { ":\($0)" } ?? "")"
    return LoginOrigin.fillable(origin) ? origin : nil
  }
}

public struct PickerRow: Sendable, Equatable, Identifiable {
  public var item: VaultItem

  public var id: String { item.id }
}

public enum LoginPicker {
  public static let mostRows = 500
  public static let longestSearch = 200

  public static func rows(items: [VaultItem], manifest: MirrorManifest?, requestOrigin: String?, search: String) -> [PickerRow] {
    guard let manifest, manifest.enabled, let requestOrigin, LoginOrigin.fillable(requestOrigin) else { return [] }
    let needle = String(search.prefix(longestSearch)).lowercased().trimmingCharacters(in: .whitespacesAndNewlines)
    var rows: [PickerRow] = []
    for item in items where item.origin == requestOrigin && manifest.isLive(item) && item.isWellFormed {
      if !needle.isEmpty, ![item.username.lowercased(), item.profile.lowercased()].contains(where: { $0.contains(needle) }) { continue }
      rows.append(PickerRow(item: item))
      if rows.count >= mostRows { break }
    }
    return rows.sorted { a, b in a.item.username != b.item.username ? a.item.username < b.item.username : a.item.profile < b.item.profile }
  }
}
