import ArdiaPasswords
import Foundation
import Observation

@MainActor
public final class LoginsDriver {
  public typealias Provider = @MainActor () async -> Bool?

  public let service: SyncService
  public let mirror: LoginMirror
  private let provider: Provider
  private let open: LoginMirror.Opener
  private var running = false
  private var again = false
  private var waiters: [CheckedContinuation<Void, Never>] = []
  private var generation = 0
  public var canRun: () -> Bool = { true }
  public var onReport: ((Bool?, LoginsWanted, MirrorReport) -> Void)?
  public private(set) var lastProvider: Bool?
  public private(set) var lastReport = MirrorReport()

  public init(service: SyncService, mirror: LoginMirror, provider: @escaping Provider, open: LoginMirror.Opener? = nil) {
    self.service = service
    self.mirror = mirror
    self.provider = provider
    self.open = open ?? { [weak service] record in await service?.openLogin(record) }
  }

  public func start() {
    generation += 1
    service.loginsRevoker = { [mirror] in await mirror.disable() }
    track(generation)
    refresh()
  }

  public func stop() {
    generation += 1
    service.loginsRevoker = nil
  }

  public func refresh() {
    guard canRun() else { return }
    if running {
      again = true
      return
    }
    running = true
    Task { @MainActor in
      repeat {
        again = false
        let state = await provider()
        let wanted: LoginsWanted = switch state {
        case nil: .unknown
        case false?: .off
        case true?: service.loginsWanted
        }
        let report = await mirror.run(wanted, open: open)
        lastProvider = state
        lastReport = report
        onReport?(state, wanted, report)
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
      _ = (service.snapshot, service.isEnabled, service.hasReadCache, service.phase)
    } onChange: { [weak self] in
      Task { @MainActor [weak self] in
        guard let self, self.generation == current else { return }
        self.refresh()
        self.track(current)
      }
    }
  }
}
