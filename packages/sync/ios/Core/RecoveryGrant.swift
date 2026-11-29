import Foundation

public protocol RecoveryGrantAttempt: AnyObject {
  func start(_ done: @escaping (Bool) -> Void)
  func cancel()
}

public final class RecoveryGrant: @unchecked Sendable {
  public struct Epochs: Equatable, Sendable {
    public let key: UInt64
    public let disclosure: UInt64
  }

  public enum Revocation: String, Sendable {
    case dismissed, locked, slept, keyChanged
  }

  public static let defaultValidity: UInt64 = 60 * NSEC_PER_SEC

  private struct Pending {
    let token: UInt64
    let epochs: Epochs
    let attempt: RecoveryGrantAttempt
    var waiters: [(Epochs?) -> Void]
  }

  private let lock = NSLock()
  private let validity: UInt64
  private let now: () -> UInt64
  private let makeAttempt: () -> RecoveryGrantAttempt
  private var keyEpoch: UInt64 = 0
  private var disclosureEpoch: UInt64 = 0
  private var grantedAt: UInt64?
  private var grantedFor: Epochs?
  private var pending: Pending?
  private var tokens: UInt64 = 0

  public init(validity: UInt64 = RecoveryGrant.defaultValidity, now: @escaping () -> UInt64 = { clock_gettime_nsec_np(CLOCK_MONOTONIC) }, makeAttempt: @escaping () -> RecoveryGrantAttempt) {
    self.validity = validity
    self.now = now
    self.makeAttempt = makeAttempt
  }

  public var epochs: Epochs {
    lock.lock()
    defer { lock.unlock() }
    return currentEpochs
  }

  private var currentEpochs: Epochs { Epochs(key: keyEpoch, disclosure: disclosureEpoch) }

  public func confirm(expecting expected: Epochs? = nil, _ done: @escaping (Epochs?) -> Void) {
    lock.lock()
    let epochs = currentEpochs
    if let expected, expected != epochs {
      lock.unlock()
      return done(nil)
    }
    if grantHolds(for: epochs) {
      lock.unlock()
      return done(epochs)
    }
    if var waiting = pending, waiting.epochs == epochs {
      waiting.waiters.append(done)
      pending = waiting
      lock.unlock()
      return
    }
    tokens &+= 1
    let token = tokens
    let attempt = makeAttempt()
    pending = Pending(token: token, epochs: epochs, attempt: attempt, waiters: [done])
    lock.unlock()
    attempt.start { [weak self] granted in self?.finish(token: token, granted: granted) }
  }

  public func revoke(_ reason: Revocation) {
    lock.lock()
    if reason == .keyChanged { keyEpoch &+= 1 }
    disclosureEpoch &+= 1
    grantedAt = nil
    grantedFor = nil
    let abandoned = pending
    pending = nil
    lock.unlock()
    abandoned?.attempt.cancel()
    abandoned?.waiters.forEach { $0(nil) }
  }

  @discardableResult
  public func changeKey(_ change: () -> Bool) -> Bool {
    lock.lock()
    let changed = change()
    guard changed else {
      lock.unlock()
      return false
    }
    keyEpoch &+= 1
    disclosureEpoch &+= 1
    grantedAt = nil
    grantedFor = nil
    let abandoned = pending
    pending = nil
    lock.unlock()
    abandoned?.attempt.cancel()
    abandoned?.waiters.forEach { $0(nil) }
    return true
  }

  public func isValid(_ epochs: Epochs) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return epochs == currentEpochs && grantHolds(for: epochs)
  }

  public func disclose<T>(_ epochs: Epochs, _ body: () throws -> T) rethrows -> T? {
    lock.lock()
    defer { lock.unlock() }
    guard epochs == currentEpochs, grantHolds(for: epochs) else { return nil }
    return try body()
  }

  private func grantHolds(for epochs: Epochs) -> Bool {
    guard let grantedAt, grantedFor == epochs else { return false }
    return now() &- grantedAt < validity
  }

  private func finish(token: UInt64, granted: Bool) {
    lock.lock()
    guard let done = pending, done.token == token else {
      lock.unlock()
      return
    }
    pending = nil
    let current = done.epochs == currentEpochs
    if granted && current {
      grantedAt = now()
      grantedFor = done.epochs
    }
    lock.unlock()
    let answer = granted && current ? done.epochs : nil
    done.waiters.forEach { $0(answer) }
  }
}
