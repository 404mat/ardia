import ArdiaPasswords
import ArdiaShared
import ArdiaSyncCore
import Foundation
import JavaScriptCore
import Testing
@testable import ArdiaSync

final class Gate: @unchecked Sendable {
  private let lock = NSLock()
  private var released = false
  private var waiting = 0
  private var continuations: [CheckedContinuation<Void, Never>] = []

  func wait() async {
    await withCheckedContinuation { continuation in
      let now = lock.withLock { () -> Bool in
        waiting += 1
        if released { return true }
        continuations.append(continuation)
        return false
      }
      if now { continuation.resume() }
    }
  }

  func untilWaiting(within limit: Duration = .seconds(30), sourceLocation: SourceLocation = #_sourceLocation) async {
    let start = ContinuousClock.now
    while lock.withLock({ waiting == 0 }) {
      guard ContinuousClock.now - start < limit else {
        Issue.record("the gated call never arrived", sourceLocation: sourceLocation)
        release()
        return
      }
      await Task.yield()
    }
  }

  func release() {
    let pending = lock.withLock { () -> [CheckedContinuation<Void, Never>] in
      released = true
      defer { continuations = [] }
      return continuations
    }
    for continuation in pending { continuation.resume() }
  }
}
