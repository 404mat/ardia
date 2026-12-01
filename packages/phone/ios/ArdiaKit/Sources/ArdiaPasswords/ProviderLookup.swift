import Foundation

public actor ProviderLookup {
  public static let seconds: Double = 5

  private let read: @Sendable () async -> Bool
  private var outstanding: Task<Void, Never>?
  private var waiting: [UUID: CheckedContinuation<ProviderState, Never>] = [:]

  public init(_ read: @escaping @Sendable () async -> Bool) {
    self.read = read
  }

  public var waiters: Int { waiting.count }

  public func state(within seconds: Double = ProviderLookup.seconds) async -> ProviderState {
    if outstanding == nil {
      let read = read
      outstanding = Task { [weak self] in
        let enabled = await read()
        await self?.answer(enabled ? .on : .off)
      }
    }
    let id = UUID()
    return await withCheckedContinuation { continuation in
      waiting[id] = continuation
      Task { [weak self] in
        try? await Task.sleep(for: .seconds(seconds))
        await self?.timeOut(id)
      }
    }
  }

  private func answer(_ state: ProviderState) {
    outstanding = nil
    let answered = waiting
    waiting = [:]
    for continuation in answered.values { continuation.resume(returning: state) }
  }

  private func timeOut(_ id: UUID) {
    waiting.removeValue(forKey: id)?.resume(returning: .unknown)
  }
}
