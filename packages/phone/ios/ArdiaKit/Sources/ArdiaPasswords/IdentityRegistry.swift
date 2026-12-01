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

#if os(iOS)
public struct SystemIdentityRegistry: IdentityRegistry {
  public init() {}

  public func isEnabled() async -> Bool {
    await ASCredentialIdentityStore.shared.state().isEnabled
  }

  public func replace(with identities: [LoginIdentity]) async throws {
    try await ASCredentialIdentityStore.shared.replaceCredentialIdentities(identities.map(Self.system))
  }

  public func remove(_ identities: [LoginIdentity]) async throws {
    guard !identities.isEmpty else { return }
    try await ASCredentialIdentityStore.shared.removeCredentialIdentities(identities.map(Self.system))
  }

  public func removeAll() async throws {
    try await ASCredentialIdentityStore.shared.removeAllCredentialIdentities()
  }

  static func system(_ identity: LoginIdentity) -> any ASCredentialIdentity {
    ASPasswordCredentialIdentity(serviceIdentifier: ASCredentialServiceIdentifier(identifier: identity.origin, type: .URL), user: identity.username, recordIdentifier: identity.recordId)
  }
}
#endif
