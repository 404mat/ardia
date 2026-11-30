import Foundation

public enum LegacyPasswords {
  private static let prefix = "pw:"
  private static let marker = Data("\"pw:".utf8)

  public static func hide(_ json: Data, keys: SyncKeys) -> String? {
    guard json.range(of: marker) != nil else { return String(decoding: json, as: UTF8.self) }
    do {
      return String(decoding: try rewrite(json, keys: keys, hiding: true), as: UTF8.self)
    } catch {
      let problem = error as NSError
      NSLog("[sync] a sync document with legacy passwords couldn't be sealed (%@ %ld); not reading it", problem.domain, problem.code)
      return nil
    }
  }

  public static func restore(_ json: Data, keys: SyncKeys) throws -> Data {
    guard json.range(of: marker) != nil else { return json }
    return try rewrite(json, keys: keys, hiding: false)
  }

  private static func rewrite(_ json: Data, keys: SyncKeys, hiding: Bool) throws -> Data {
    let tree: Any
    do {
      tree = try JSONSerialization.jsonObject(with: json, options: [.fragmentsAllowed])
    } catch {
      tree = try JSONSerialization.jsonObject(with: withoutLoneSurrogates(json), options: [.fragmentsAllowed])
    }
    return try JSONSerialization.data(withJSONObject: try walk(tree, keys: keys, hiding: hiding), options: [.fragmentsAllowed, .withoutEscapingSlashes])
  }

  private static func withoutLoneSurrogates(_ json: Data) -> Data {
    let bytes = [UInt8](json)
    var out = [UInt8]()
    out.reserveCapacity(bytes.count)
    func unit(_ i: Int) -> Int? {
      guard i + 5 < bytes.count, bytes[i] == 0x5C, bytes[i + 1] == 0x75 else { return nil }
      return Int(String(decoding: bytes[(i + 2)...(i + 5)], as: UTF8.self), radix: 16)
    }
    var i = 0
    while i < bytes.count {
      guard bytes[i] == 0x5C, i + 1 < bytes.count else {
        out.append(bytes[i])
        i += 1
        continue
      }
      if let value = unit(i), (0xD800...0xDFFF).contains(value) {
        if value <= 0xDBFF, let next = unit(i + 6), (0xDC00...0xDFFF).contains(next) {
          out.append(contentsOf: bytes[i..<(i + 12)])
          i += 12
        } else {
          out.append(contentsOf: Array(#"\ufffd"#.utf8))
          i += 6
        }
      } else {
        out.append(contentsOf: bytes[i...(i + 1)])
        i += 2
      }
    }
    return Data(out)
  }

  private static func walk(_ node: Any, keys: SyncKeys, hiding: Bool) throws -> Any {
    if let list = node as? [Any] { return try list.map { try walk($0, keys: keys, hiding: hiding) } }
    guard var object = node as? [String: Any] else { return node }
    if let key = object["k"] as? String, key.hasPrefix(prefix), let value = object["v"] {
      object["v"] = try password(value, keys: keys, hiding: hiding)
      return object
    }
    for (key, value) in object {
      if !key.hasPrefix(prefix) {
        object[key] = try walk(value, keys: keys, hiding: hiding)
      } else if value is String {
        object[key] = nil
      } else if var record = value as? [String: Any], let inner = record["v"] {
        record["v"] = try password(inner, keys: keys, hiding: hiding)
        object[key] = record
      }
    }
    return object
  }

  private static func password(_ value: Any, keys: SyncKeys, hiding: Bool) throws -> Any {
    guard var login = value as? [String: Any], let origin = login["o"] as? String, let username = login["u"] as? String else { return value }
    if hiding, let plain = login["p"] as? String {
      login["p"] = nil
      login["s"] = try keys.sealPassword(plain, origin: origin, username: username)
    } else if !hiding, let sealed = login["s"] as? String {
      login["s"] = nil
      login["p"] = try keys.openPassword(sealed, origin: origin, username: username)
    }
    return login
  }
}
