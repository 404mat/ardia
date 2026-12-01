import Foundation

public enum ProviderLookup {
  public static let seconds: Double = 5

  public static func state(within seconds: Double = seconds, _ read: @escaping @Sendable () async -> Bool) async -> ProviderState {
    let settled = Settled()
    return await withCheckedContinuation { continuation in
      Task {
        let enabled = await read()
        if settled.claim() { continuation.resume(returning: enabled ? .on : .off) }
      }
      Task {
        try? await Task.sleep(for: .seconds(seconds))
        if settled.claim() { continuation.resume(returning: .unknown) }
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
