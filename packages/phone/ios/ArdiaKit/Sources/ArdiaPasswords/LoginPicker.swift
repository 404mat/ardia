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
          let host = parts.percentEncodedHost, !host.isEmpty, !host.contains("%"), let written = writtenPort(identifier)
    else { return nil }
    let explicit: Int? = if case .number(let value) = written { value } else { nil }
    guard explicit == parts.port else { return nil }
    let port = explicit.flatMap { $0 == 443 ? nil : $0 }
    let origin = "https://\(host.lowercased())\(port.map { ":\($0)" } ?? "")"
    return LoginOrigin.fillable(origin) ? origin : nil
  }

  enum WrittenPort: Equatable {
    case absent
    case number(Int)
  }

  static func writtenPort(_ identifier: String) -> WrittenPort? {
    guard let schemeEnd = identifier.range(of: "://") else { return nil }
    let rest = identifier[schemeEnd.upperBound...]
    let authority = rest.prefix { !"/?#".contains($0) }
    guard !authority.contains("@"), !authority.contains("[") else { return nil }
    guard let colon = authority.firstIndex(of: ":") else { return .absent }
    let digits = authority[authority.index(after: colon)...]
    guard (1...5).contains(digits.count), digits.allSatisfy({ $0.isASCII && $0.isNumber }), digits.first != "0", let value = Int(digits), value <= 65535 else { return nil }
    return .number(value)
  }
}

public struct PickerRow: Sendable, Equatable, Identifiable {
  public var pick: LoginPick
  public var profile: String

  public var id: String { pick.id }
  public var username: String { pick.username }
  public var origin: String { pick.origin }
}

public enum LoginPicker {
  public static let mostRows = 500
  public static let longestSearch = 200

  public static func rows(shelf: LoginShelf?, requestOrigin: String?) -> [PickerRow] {
    guard let shelf, let requestOrigin, LoginOrigin.fillable(requestOrigin) else { return [] }
    var rows: [PickerRow] = []
    for entry in shelf.index.entries where entry.origin == requestOrigin && entry.isWellFormed {
      rows.append(PickerRow(pick: shelf.pick(entry), profile: entry.profile))
      if rows.count >= mostRows { break }
    }
    return rows.sorted { a, b in a.username != b.username ? a.username < b.username : a.profile < b.profile }
  }

  public static func matching(_ rows: [PickerRow], search: String) -> [PickerRow] {
    let needle = String(search.prefix(longestSearch)).lowercased().trimmingCharacters(in: .whitespacesAndNewlines)
    guard !needle.isEmpty else { return rows }
    return rows.filter { row in [row.username.lowercased(), row.profile.lowercased()].contains { $0.contains(needle) } }
  }
}
