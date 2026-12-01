import ArdiaPasswords
import Foundation
import Observation

@MainActor
public final class LoginsDriver {
  public typealias Provider = @MainActor (Int) async -> ProviderState

  public let service: SyncService
  public let publisher: LoginsPublisher
  private let provider: Provider
  private let key: LoginsPublisher.KeySource
  private var running = false
  private var again = false
  private var waiters: [CheckedContinuation<Void, Never>] = []
  private var generation = 0
  public var canRun: () -> Bool = { true }
  public var onReport: ((LoginsInputs, PublishReport) -> Void)?
  public private(set) var lastInputs: LoginsInputs?
  public private(set) var lastReport = PublishReport()

  public init(service: SyncService, publisher: LoginsPublisher, provider: @escaping Provider, key: LoginsPublisher.KeySource? = nil) {
    self.service = service
    self.publisher = publisher
    self.provider = provider
    self.key = key ?? { @MainActor [weak service] in service?.loginsPasswordKey() }
  }

  public func start() {
    generation += 1
    service.loginsRevoker = { [publisher] serial in await publisher.revoke(serial: serial) == .removed }
    track(generation)
    refresh()
  }

  public func stop() {
    generation += 1
    service.loginsRevoker = nil
  }

  public func refresh() {
    guard canRun(), service.isStarted else { return }
    if running {
      again = true
      return
    }
    running = true
    Task { @MainActor in
      repeat {
        again = false
        let begun = await publisher.currentEpoch
        let state = await provider(begun)
        let inputs = LoginsInputs(provider: state, connection: service.loginsConnection, view: service.loginsView)
        let report = await publisher.run(inputs, key: key, since: begun)
        lastInputs = inputs
        lastReport = report
        if report.superseded { again = true }
        onReport?(inputs, report)
      } while again
      running = false
      let done = waiters
      waiters = []
      for waiter in done { waiter.resume() }
    }
  }

  public func idle() async {
    guard running else { return }
    await withCheckedContinuation { waiters.append($0) }
  }

  private func track(_ current: Int) {
    let service = service
    withObservationTracking {
      _ = (service.snapshot, service.isEnabled, service.hasReadCache, service.phase, service.loginsConnection, service.isStarted, service.loginsViewIsCurrent)
    } onChange: { [weak self] in
      Task { @MainActor [weak self] in
        guard let self, self.generation == current else { return }
        self.refresh()
        self.track(current)
      }
    }
  }
}
