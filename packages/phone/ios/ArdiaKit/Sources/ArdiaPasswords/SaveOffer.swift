import Foundation

public enum SaveOffer {
  public enum Decision: String, Sendable {
    case nothing
    case save
    case update
  }

  public struct Budget: Sendable {
    public static let most = 5
    public static let window: TimeInterval = 10
    public let document: Int
    private var charged: [TimeInterval] = []

    public init(document: Int) {
      self.document = document
    }

    public mutating func charge(at now: TimeInterval) -> Bool {
      charged.removeAll { now - $0 >= Self.window || $0 > now }
      guard charged.count < Self.most else { return false }
      charged.append(now)
      return true
    }
  }

  public static let mostNeverSaved = 500
  public static let mostNeverSavedBytes = 256 * 1024

  public static func watchedOrigin(isPrivate: Bool, committedURL: String?, loginsLive: Bool, offersToSave: Bool, neverSaved: [String]) -> String? {
    guard !isPrivate, loginsLive, offersToSave, let committedURL, let origin = RequestedOrigin.canonical(committedURL), !neverSaved.contains(origin) else { return nil }
    return origin
  }

  public static func decide(_ entries: [IndexEntry]?, owner: String, origin: String, username: String, sealed: String) -> Decision {
    guard let entries else { return .save }
    let same = entries.filter { bytes($0.owner, owner) && bytes($0.origin, origin) && bytes($0.username, username) }
    if same.contains(where: { bytes($0.sealed, sealed) }) { return .nothing }
    return same.isEmpty ? .save : .update
  }

  static func bytes(_ left: String, _ right: String) -> Bool {
    left.utf8.elementsEqual(right.utf8)
  }

  public static func token() -> String {
    (0..<16).map { _ in String(format: "%02x", UInt8.random(in: 0...255)) }.joined()
  }

  public static func neverSaving(_ origin: String, in list: [String]) -> [String] {
    var kept = list.filter { $0 != origin }
    kept.append(origin)
    return Array(kept.suffix(mostNeverSaved))
  }
}
