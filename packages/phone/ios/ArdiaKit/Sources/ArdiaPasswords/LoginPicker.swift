import Foundation

public struct RequestedSite: Sendable, Equatable {
  public var host: String
  public var isDomain: Bool

  public init(host: String, isDomain: Bool) {
    self.host = host
    self.isDomain = isDomain
  }

  public static func from(identifier: String, isDomain: Bool) -> RequestedSite? {
    guard identifier.utf8.count <= 2048 else { return nil }
    if isDomain {
      let host = identifier.lowercased()
      return host.isEmpty || host.contains(where: { $0 == "/" || $0 == ":" || $0.isWhitespace }) ? nil : RequestedSite(host: host, isDomain: true)
    }
    guard let parts = URLComponents(string: identifier), parts.scheme?.lowercased() == "https", let host = parts.host?.lowercased(), !host.isEmpty else { return nil }
    return RequestedSite(host: host.hasSuffix(".") ? String(host.dropLast()) : host, isDomain: false)
  }
}

public struct PickerRow: Sendable, Equatable, Identifiable {
  public var item: VaultItem
  public var host: String
  public var matchesRequest: Bool

  public var id: String { item.id }
}

public enum LoginPicker {
  public static let mostRows = 500
  public static let longestSearch = 200

  public static func rows(items: [VaultItem], manifest: MirrorManifest?, requested: [RequestedSite], search: String) -> [PickerRow] {
    guard let manifest, manifest.enabled else { return [] }
    let needle = String(search.prefix(longestSearch)).lowercased().trimmingCharacters(in: .whitespacesAndNewlines)
    var rows: [PickerRow] = []
    for item in items where manifest.isLive(item) && item.isWellFormed {
      guard let host = LoginOrigin.host(of: item.origin) else { continue }
      if !needle.isEmpty, ![host, item.username.lowercased(), item.profile.lowercased()].contains(where: { $0.contains(needle) }) { continue }
      rows.append(PickerRow(item: item, host: host, matchesRequest: requested.contains { sameSite(host, $0.host) }))
    }
    rows.sort { a, b in
      if a.matchesRequest != b.matchesRequest { return a.matchesRequest }
      if a.host != b.host { return a.host < b.host }
      if a.item.username != b.item.username { return a.item.username < b.item.username }
      return a.item.profile < b.item.profile
    }
    return Array(rows.prefix(mostRows))
  }

  static func sameSite(_ a: String, _ b: String) -> Bool {
    a == b || a.hasSuffix("." + b) || b.hasSuffix("." + a)
  }
}
