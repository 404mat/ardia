import Foundation
#if os(iOS)
import AuthenticationServices
#endif

public struct LoginIdentity: Sendable, Hashable {
  public var recordId: String
  public var origin: String
  public var username: String

  public init(recordId: String, origin: String, username: String) {
    self.recordId = recordId
    self.origin = origin
    self.username = username
  }

  public init(_ item: VaultItem) {
    self.init(recordId: item.id, origin: item.origin, username: item.username)
  }
}

public protocol IdentityRegistry: Sendable {
  func isEnabled() async -> Bool
  func replace(with identities: [LoginIdentity]) async throws
  func remove(_ identities: [LoginIdentity]) async throws
  func removeAll() async throws
}

public struct IdentityStoreTimedOut: Error {}

public enum Bounded {
  public static let identityStoreSeconds: Double = 5

  public static func run<Value: Sendable>(within seconds: Double, _ work: @escaping @Sendable () async throws -> Value) async throws -> Value {
    let settled = Settled()
    return try await withCheckedThrowingContinuation { continuation in
      Task {
        do {
          let value = try await work()
          if settled.claim() { continuation.resume(returning: value) }
        } catch {
          if settled.claim() { continuation.resume(throwing: error) }
        }
      }
      Task {
        try? await Task.sleep(for: .seconds(seconds))
        if settled.claim() { continuation.resume(throwing: IdentityStoreTimedOut()) }
      }
    }
  }

  private final class Settled: @unchecked Sendable {
    private let lock = NSLock()
    private var done = false

    func claim() -> Bool {
      lock.withLock {
        guard !done else { return false }
        done = true
        return true
      }
    }
  }
}

#if os(iOS)
public struct SystemIdentityRegistry: IdentityRegistry {
  private let seconds: Double

  public init(seconds: Double = Bounded.identityStoreSeconds) {
    self.seconds = seconds
  }

  public func isEnabled() async -> Bool {
    (try? await Bounded.run(within: seconds) { await ASCredentialIdentityStore.shared.state().isEnabled }) ?? false
  }

  public func replace(with identities: [LoginIdentity]) async throws {
    let system = identities.map(Self.system)
    try await Bounded.run(within: seconds) { try await ASCredentialIdentityStore.shared.replaceCredentialIdentities(system) }
  }

  public func remove(_ identities: [LoginIdentity]) async throws {
    guard !identities.isEmpty else { return }
    let system = identities.map(Self.system)
    try await Bounded.run(within: seconds) { try await ASCredentialIdentityStore.shared.removeCredentialIdentities(system) }
  }

  public func removeAll() async throws {
    try await Bounded.run(within: seconds) { try await ASCredentialIdentityStore.shared.removeAllCredentialIdentities() }
  }

  static func system(_ identity: LoginIdentity) -> any ASCredentialIdentity {
    ASPasswordCredentialIdentity(serviceIdentifier: ASCredentialServiceIdentifier(identifier: identity.origin, type: .URL), user: identity.username, recordIdentifier: identity.recordId)
  }
}
#endif
