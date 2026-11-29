import Foundation

public struct PictureInPictureReturn: Sendable {
  public static let window: TimeInterval = 1.5

  private var ended: (pageID: String, at: TimeInterval)?
  private var activeSince: TimeInterval?
  private var inFront = true

  public init() {}

  public mutating func resignedActive() {
    inFront = false
    activeSince = nil
  }

  public mutating func becameActive(at now: TimeInterval) -> String? {
    inFront = true
    activeSince = now
    guard let ended, now - ended.at <= Self.window else { return nil }
    self.ended = nil
    return ended.pageID
  }

  public mutating func pictureInPictureEnded(_ pageID: String, at now: TimeInterval) -> String? {
    if inFront, let activeSince, now - activeSince <= Self.window {
      ended = nil
      return pageID
    }
    ended = (pageID, now)
    return nil
  }

  public mutating func playedOnAfterEnding(_ pageID: String, at now: TimeInterval) -> String? {
    guard inFront, let ended, ended.pageID == pageID, now - ended.at <= Self.window else { return nil }
    self.ended = nil
    return pageID
  }

  public mutating func forget(_ pageID: String) {
    if ended?.pageID == pageID { ended = nil }
  }
}
