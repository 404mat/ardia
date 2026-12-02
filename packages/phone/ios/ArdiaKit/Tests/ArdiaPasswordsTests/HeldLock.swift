import CryptoKit
import Foundation
import Testing
@testable import ArdiaPasswords

final class HeldLock: @unchecked Sendable {
  fileprivate let letGo = DispatchSemaphore(value: 0)

  func release() {
    letGo.signal()
  }
}

func holdLock(_ lock: VaultLock, events: EventLog, label: String = "extension") async -> HeldLock {
  let held = HeldLock()
  Thread {
    _ = lock.held(within: 60) {
      events.add("\(label) holds")
      held.letGo.wait()
      events.add("\(label) done")
    }
  }.start()
  for _ in 0..<10_000_000 where events.index("\(label) holds") == nil { await Task.yield() }
  return held
}
