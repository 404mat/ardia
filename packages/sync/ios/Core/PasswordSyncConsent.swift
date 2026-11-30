import Foundation

public enum SyncedPasswordWrite {
  public static let saved = "saved"
  public static let conflict = "conflict"
  public static let failed = "failed"

  public static func of(_ error: String?) -> String {
    guard let error else { return saved }
    if error == conflict { return conflict }
    NSLog("[sync] writing a synced password: %@", error)
    return failed
  }
}

public final class PasswordSyncConsent: @unchecked Sendable {
  public struct Ticket: Equatable, Sendable {
    let binding: String
    let generation: UInt64
  }

  public static let account = "password-sync-consent"
  static let maxProfileBytes = 256
  static let maxScopeBytes = 512
  static let maxBindings = 4096
  private static let separator: Character = "\u{0}"

  private let store: SyncKeyStore
  private let lock = NSLock()
  private var granted: Set<String>?
  private var generation: UInt64 = 0

  public init(store: SyncKeyStore) { self.store = store }

  public static func binding(chain: String, profile: String, scope: String) -> String? {
    let parts = [chain, profile, scope]
    guard !chain.isEmpty, !scope.isEmpty, profile.utf8.count <= maxProfileBytes, scope.utf8.count <= maxScopeBytes,
          chain.utf8.count <= maxScopeBytes, !parts.contains(where: { $0.contains(separator) }) else { return nil }
    return parts.joined(separator: String(separator))
  }

  public func ticket(chain: String, profile: String, scope: String) -> Ticket? {
    Self.binding(chain: chain, profile: profile, scope: scope).flatMap(ticket)
  }

  public func ticket(_ binding: String) -> Ticket? {
    lock.lock()
    defer { lock.unlock() }
    return loaded().contains(binding) ? Ticket(binding: binding, generation: generation) : nil
  }

  public func holds(_ ticket: Ticket) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    return ticket.generation == generation && loaded().contains(ticket.binding)
  }

  public func grant(_ binding: String) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    var next = loaded()
    if next.contains(binding) { return true }
    guard next.count < Self.maxBindings else { return false }
    next.insert(binding)
    guard persist(next) else { return false }
    granted = next
    return true
  }

  public func revoke(profile: String, scope: String) {
    let suffix = "\(Self.separator)\(profile)\(Self.separator)\(scope)"
    lock.lock()
    defer { lock.unlock() }
    generation &+= 1
    let next = loaded().filter { !$0.hasSuffix(suffix) }
    if persist(next) {
      granted = next
    } else {
      granted = []
    }
  }

  public func revokeAll() {
    lock.lock()
    defer { lock.unlock() }
    generation &+= 1
    store.delete(account: Self.account)
    granted = []
  }

  public func cancelQueued() {
    lock.lock()
    defer { lock.unlock() }
    generation &+= 1
  }

  private func loaded() -> Set<String> {
    if let granted { return granted }
    let read = store.load(account: Self.account).flatMap(Self.decode) ?? []
    granted = read
    return read
  }

  private func persist(_ bindings: Set<String>) -> Bool {
    if bindings.isEmpty {
      store.delete(account: Self.account)
      return store.load(account: Self.account) == nil
    }
    guard let data = try? JSONSerialization.data(withJSONObject: bindings.sorted()) else { return false }
    return store.save(data, account: Self.account)
  }

  private static func decode(_ data: Data) -> Set<String>? {
    guard let list = (try? JSONSerialization.jsonObject(with: data)) as? [String], list.count <= maxBindings else { return nil }
    return Set(list.filter { $0.split(separator: separator, omittingEmptySubsequences: false).count == 3 })
  }
}
