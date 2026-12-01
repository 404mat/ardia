import Foundation

public final class FillGate: @unchecked Sendable {
  public enum Outcome: Equatable {
    case fill
    case refused
    case cancelled
  }

  private let lock = NSLock()
  private var attempt = 0
  private var ended = false

  public init() {}

  public var isEnded: Bool { lock.withLock { ended } }

  public func begin() -> Int? {
    lock.withLock {
      guard !ended else { return nil }
      attempt += 1
      return attempt
    }
  }

  public func cancel() {
    lock.withLock {
      ended = true
      attempt += 1
    }
  }

  public func decide(attempt: Int, authenticated: Bool, requestOrigin: String?, recordId: String, username: String? = nil, item: VaultItem?, secret: VaultSecret?, manifest: MirrorManifest?) -> Outcome {
    lock.withLock {
      guard !ended, attempt == self.attempt else { return .cancelled }
      guard authenticated, let item, let secret,
            CredentialCheck.handOver(requestOrigin: requestOrigin, recordId: recordId, username: username, item: item, secret: secret, manifest: manifest)
      else {
        ended = true
        return .refused
      }
      ended = true
      return .fill
    }
  }
}
