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
    private var charged: [TimeInterval] = []

    public init() {}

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

  public static func decide(_ entries: [IndexEntry]?, origin: String, username: String, sealed: String) -> Decision {
    guard let entries else { return .save }
    let same = entries.filter { $0.origin == origin && $0.username == username }
    if same.contains(where: { $0.sealed == sealed }) { return .nothing }
    return same.isEmpty ? .save : .update
  }

  public static func neverSaving(_ origin: String, in list: [String]) -> [String] {
    var kept = list.filter { $0 != origin }
    kept.append(origin)
    return Array(kept.suffix(mostNeverSaved))
  }
}
