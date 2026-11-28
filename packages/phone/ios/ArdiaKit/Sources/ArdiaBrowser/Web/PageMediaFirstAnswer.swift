import Foundation

@MainActor
final class PageMediaFirstAnswer<Answer: Sendable> {
  private var waiting: CheckedContinuation<Answer, Never>?

  init(_ waiting: CheckedContinuation<Answer, Never>) {
    self.waiting = waiting
  }

  func give(_ answer: Answer) {
    waiting?.resume(returning: answer)
    waiting = nil
  }
}
