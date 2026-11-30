import Foundation

public enum PageMediaRetention {
  public struct Candidate: Sendable, Equatable {
    public var id: String
    public var audible: Bool
    public var startedAt: TimeInterval
    public var pausedAt: TimeInterval?

    public init(id: String, audible: Bool, startedAt: TimeInterval, pausedAt: TimeInterval?) {
      self.id = id
      self.audible = audible
      self.startedAt = startedAt
      self.pausedAt = pausedAt
    }
  }

  public struct Kept: Sendable, Equatable {
    public var audible: [String]
    public var paused: [String]
    public var nextExpiry: TimeInterval?
  }

  public static let pausedSlots = 2
  public static let pausedFor: TimeInterval = 600

  public static func kept(_ candidates: [Candidate], now: TimeInterval) -> Kept {
    let audible = candidates.filter(\.audible).sorted { $0.startedAt > $1.startedAt }.map(\.id)
    let fresh = candidates.filter { !$0.audible && now - ($0.pausedAt ?? now) < pausedFor }.sorted { ($0.pausedAt ?? 0) > ($1.pausedAt ?? 0) }
    let paused = fresh.prefix(pausedSlots)
    let nextExpiry = paused.compactMap(\.pausedAt).map { $0 + pausedFor }.min()
    return Kept(audible: Array(audible), paused: paused.map(\.id), nextExpiry: nextExpiry)
  }
}
