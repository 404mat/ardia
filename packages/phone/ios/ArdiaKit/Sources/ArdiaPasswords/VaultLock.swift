import Foundation

public struct VaultLock: Sendable {
  public let url: URL

  public init(url: URL) {
    self.url = url
  }

  public static var shared: VaultLock? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AutoFillCounts.appGroup).map { VaultLock(url: $0.appending(path: "logins.lock")) }
  }

  public func held<Value>(_ body: () throws -> Value) rethrows -> Value? {
    let descriptor = open(url.path, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
    guard descriptor >= 0 else { return nil }
    defer { close(descriptor) }
    var locked = flock(descriptor, LOCK_EX)
    while locked != 0, errno == EINTR { locked = flock(descriptor, LOCK_EX) }
    guard locked == 0 else { return nil }
    defer { flock(descriptor, LOCK_UN) }
    return try body()
  }
}
