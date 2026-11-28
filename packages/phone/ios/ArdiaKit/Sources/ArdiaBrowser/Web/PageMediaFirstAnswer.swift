import Foundation

@MainActor
public final class PageMediaFirstAnswer<Answer: Sendable> {
  private var waiting: CheckedContinuation<Answer, Never>?

  public init(_ waiting: CheckedContinuation<Answer, Never>) {
    self.waiting = waiting
  }

  public func give(_ answer: Answer) {
    waiting?.resume(returning: answer)
    waiting = nil
  }
}
