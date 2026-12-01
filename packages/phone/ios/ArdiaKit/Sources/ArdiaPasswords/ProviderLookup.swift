import Foundation

public actor ProviderLookup {
  public static let seconds: Double = 5

  private struct NativeRead: Equatable {
    let id: UUID
    let epoch: Int
  }

  private let read: @Sendable () async -> Bool
  private var running: NativeRead?
  private var abandoned: NativeRead?
  private var waiting: [UUID: [UUID: CheckedContinuation<Bool?, Never>]] = [:]

  public init(_ read: @escaping @Sendable () async -> Bool) {
    self.read = read
  }

  public var waiters: Int { waiting.values.reduce(0) { $0 + $1.count } }
  public var nativeReadsInFlight: Int { (running == nil ? 0 : 1) + (abandoned == nil ? 0 : 1) }

  public func state(epoch: Int, within seconds: Double = ProviderLookup.seconds) async -> ProviderState {
    let deadline = ContinuousClock.now + .seconds(seconds)
    while ContinuousClock.now < deadline {
      guard let current = running else {
        running = start(epoch: epoch)
        continue
      }
      let left = deadline - ContinuousClock.now
      guard let enabled = await answer(of: current, within: left) else {
        if running == current, abandoned == nil {
          abandoned = current
          running = nil
        }
        return .unknown
      }
      if current.epoch == epoch { return enabled ? .on : .off }
    }
    return .unknown
  }

  private func start(epoch: Int) -> NativeRead {
    let native = NativeRead(id: UUID(), epoch: epoch)
    let read = read
    Task { [weak self] in
      let enabled = await read()
      await self?.finished(native, enabled: enabled)
    }
    return native
  }

  private func answer(of native: NativeRead, within left: Duration) async -> Bool? {
    let waiter = UUID()
    return await withCheckedContinuation { continuation in
      waiting[native.id, default: [:]][waiter] = continuation
      Task { [weak self] in
        try? await Task.sleep(for: left)
        await self?.timeOut(native.id, waiter)
      }
    }
  }

  private func finished(_ native: NativeRead, enabled: Bool) {
    if running == native { running = nil }
    if abandoned == native { abandoned = nil }
    for continuation in (waiting.removeValue(forKey: native.id) ?? [:]).values {
      continuation.resume(returning: enabled)
    }
  }

  private func timeOut(_ id: UUID, _ waiter: UUID) {
    guard let continuation = waiting[id]?.removeValue(forKey: waiter) else { return }
    if waiting[id]?.isEmpty == true { waiting[id] = nil }
    continuation.resume(returning: nil)
  }
}
