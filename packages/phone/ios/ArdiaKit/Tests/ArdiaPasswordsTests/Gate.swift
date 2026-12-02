import CryptoKit
import Foundation
import Testing
@testable import ArdiaPasswords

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

  func untilWaiting() async {
    for _ in 0..<1_000_000 where lock.withLock({ waiting == 0 }) { await Task.yield() }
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
