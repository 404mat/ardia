import CryptoKit
import Foundation

public enum ProviderState: String, Sendable, Equatable, CaseIterable {
  case on
  case off
  case unknown
}

public enum LoginsView: Sendable, Equatable {
  case unread
  case current(OfferedLogins)
}

public struct LoginsConnection: Sendable, Equatable {
  public var id: String?
  public var serial: Int

  public init(id: String?, serial: Int) {
    self.id = id
    self.serial = serial
  }
}

public struct LoginsInputs: Sendable, Equatable {
  public var provider: ProviderState
  public var connection: LoginsConnection
  public var view: LoginsView

  public init(provider: ProviderState, connection: LoginsConnection, view: LoginsView) {
    self.provider = provider
    self.connection = connection
    self.view = view
  }
}

public enum StateBinding: Sendable, Equatable {
  case none
  case bound(connection: String, content: String)
  case unavailable
  case malformed
}

public enum PublishDecision: String, Sendable, Equatable {
  case revoke
  case hold
  case activate
  case replace
}

public enum RevokeOutcome: String, Sendable, Equatable {
  case removed
  case denied
  case pending
  case failed
}

public enum LoginsRules {
  public static func decide(revokeOwed: Bool, provider: ProviderState, connection: String?, state: StateBinding, view: LoginsView) -> PublishDecision {
    if revokeOwed { return .revoke }
    guard let connection else { return .revoke }
    if provider == .off { return .revoke }
    switch state {
    case .malformed: return .revoke
    case .bound(let written, _) where written != connection: return .revoke
    case .unavailable: return .hold
    case .none, .bound: break
    }
    if provider == .unknown { return .hold }
    guard case .current(let offered) = view else { return .hold }
    guard case .bound(_, let content) = state else { return .activate }
    return content == offered.content ? .hold : .replace
  }
}

public enum MirrorCount: String, Sendable {
  case storeFailed = "passwords_store_failed"
}

public struct PublishReport: Sendable, Equatable {
  public var decision: PublishDecision?
  public var revoke: RevokeOutcome?
  public var published = 0
  public var storeFailed = 0
  public var superseded = false
  public var stale = false
  public var lockBusy = false
  public var leftOnPhone = false

  public init(decision: PublishDecision? = nil) {
    self.decision = decision
  }
}

public struct LoginsStatus: Sendable, Equatable {
  public var provider: ProviderState
  public var leftOnPhone: Bool
  public var count: Int

  public init(provider: ProviderState, leftOnPhone: Bool, count: Int) {
    self.provider = provider
    self.leftOnPhone = leftOnPhone
    self.count = count
  }

  @MainActor
  public static func sample(_ publisher: LoginsPublisher, provider: @MainActor (Int) async -> ProviderState) async -> LoginsStatus {
    let state = await provider(publisher.currentEpoch)
    let left = await publisher.leftOnPhone
    let count = state == .on ? await publisher.publishedCount() : 0
    return LoginsStatus(provider: state, leftOnPhone: left, count: count)
  }
}

public actor LoginsPublisher {
  public typealias KeySource = @Sendable () async -> Data?

  public static let lockWait = 3.0
  public static let retryEvery: Duration = .seconds(2)
  public static let mostRetries = 150

  private let store: any LoginStore
  private let files: LoginFiles
  private let lock: VaultLock
  private let note: @Sendable (MirrorCount) -> Void
  private let lockWait: Double
  private let retryEvery: Duration
  private var settled: (@Sendable () -> Void)?
  private var epoch = 0
  private var latestSerial = Int.min
  private var publishedIndex: LoginIndex?
  private var revokeOwed = false
  private var retrying: Task<Void, Never>?

  public init(store: any LoginStore, files: LoginFiles, lock: VaultLock, lockWait: Double = LoginsPublisher.lockWait, retryEvery: Duration = LoginsPublisher.retryEvery, note: @escaping @Sendable (MirrorCount) -> Void = { _ in }) {
    self.store = store
    self.files = files
    self.lock = lock
    self.lockWait = lockWait
    self.retryEvery = retryEvery
    self.note = note
  }

  public var leftOnPhone: Bool { revokeOwed || files.isOff }

  public var currentEpoch: Int { epoch }

  public func onRevokeSettled(_ body: @escaping @Sendable () -> Void) {
    settled = body
  }

  public func binding() -> StateBinding {
    switch store.readState() {
    case .missing:
      switch store.keyTag() {
      case .missing: return .none
      case .unavailable: return .unavailable
      case .value, .malformed: return .malformed
      }
    case .unavailable: return .unavailable
    case .malformed: return .malformed
    case .value(let state):
      switch store.keyTag() {
      case .unavailable: return .unavailable
      case .value(let tag) where tag == KeyTag(activation: state.activation, connection: state.connection): return .bound(connection: state.connection, content: state.content)
      case .missing, .malformed, .value: return .malformed
      }
    }
  }

  public func publishedCount() -> Int {
    if let publishedIndex { return publishedIndex.entries.count }
    guard !files.isOff, case .value(let state) = store.readState(), let file = files.readIndex(), let index = LoginIndex.open(file, state: state) else { return 0 }
    publishedIndex = index
    return index.entries.count
  }

  @discardableResult
  public func run(_ inputs: LoginsInputs, key: KeySource, since begun: Int? = nil) async -> PublishReport {
    var report = await pass(inputs, key: key, since: begun ?? epoch)
    report.leftOnPhone = leftOnPhone
    return report
  }

  private func pass(_ inputs: LoginsInputs, key: KeySource, since: Int) async -> PublishReport {
    var begun = since
    guard inputs.connection.serial >= latestSerial else {
      var report = PublishReport()
      report.stale = true
      return report
    }
    latestSerial = inputs.connection.serial
    let decision = LoginsRules.decide(revokeOwed: leftOnPhone, provider: inputs.provider, connection: inputs.connection.id, state: binding(), view: inputs.view)
    var report = PublishReport(decision: decision)
    switch decision {
    case .hold:
      report.published = publishedCount()
      return report
    case .revoke:
      report.revoke = revoke()
      return report
    case .replace:
      guard begun == epoch else {
        report.superseded = true
        return report
      }
      report.revoke = revoke()
      guard report.revoke == .removed else { return report }
      begun = epoch
    case .activate:
      guard begun == epoch else {
        report.superseded = true
        return report
      }
    }
    guard let connection = inputs.connection.id, LoginRecords.isConnection(connection), case .current(let offered) = inputs.view else { return report }
    guard var password = await key() else {
      fail(&report)
      return report
    }
    defer { VaultSecrets.wipe(&password) }
    guard begun == epoch, inputs.connection.serial == latestSerial else {
      report.superseded = true
      return report
    }
    activate(offered, connection: connection, serial: inputs.connection.serial, key: password, report: &report)
    return report
  }

  public func providerTurnedOff() -> RevokeOutcome {
    revoke()
  }

  public func revoke(serial: Int) -> RevokeOutcome {
    latestSerial = max(latestSerial, serial)
    return revoke()
  }

  @discardableResult
  public func revoke() -> RevokeOutcome {
    epoch += 1
    publishedIndex = nil
    let wasOwed = leftOnPhone
    var denial = Denial()
    let outcome: RevokeOutcome
    if let held = lock.held(within: lockWait, { deny(&denial) }) {
      outcome = held
    } else {
      outcome = deny(&denial) == .failed ? .failed : .pending
    }
    if denial.markerFailed { note(.storeFailed) }
    files.removeStrandedTemps()
    if outcome == .removed {
      files.removeIndex()
      revokeOwed = (try? files.clearOff()) == nil
    } else {
      revokeOwed = true
    }
    if revokeOwed {
      retrySoon()
    } else if wasOwed {
      settled?()
    }
    return outcome
  }

  private struct Denial {
    var markerFailed = false
  }

  private func deny(_ denial: inout Denial) -> RevokeOutcome {
    if (try? store.deleteAll()) != nil { return .removed }
    if (try? store.deleteState()) != nil || (try? store.denyState()) != nil { return .denied }
    if (try? files.setOff()) == nil { denial.markerFailed = true }
    return .failed
  }

  private func retrySoon() {
    guard retrying == nil else { return }
    retrying = Task { [weak self] in
      for _ in 0..<Self.mostRetries {
        guard let every = self?.retryEvery else { break }
        try? await Task.sleep(for: every)
        guard let self, await self.retryOwed() else { break }
      }
      await self?.retryDone()
    }
  }

  private func retryOwed() -> Bool {
    guard revokeOwed else { return false }
    _ = revoke()
    return revokeOwed
  }

  private func retryDone() {
    retrying = nil
  }

  private func fail(_ report: inout PublishReport) {
    note(.storeFailed)
    report.storeFailed += 1
  }

  private func activate(_ offered: OfferedLogins, connection: String, serial: Int, key: Data, report: inout PublishReport) {
    let activation = UUID().uuidString
    let indexKey = SymmetricKey(size: .bits256)
    let index = LoginIndex(activation: activation, connection: connection, truncated: offered.truncated, entries: offered.entries)
    guard let sealed = index.sealed(with: indexKey) else {
      fail(&report)
      return
    }
    let state = LoginsState(activation: activation, connection: connection, serial: serial, content: offered.content, digest: LoginRecords.digest(sealed), indexKey: indexKey.withUnsafeBytes { Data($0) })
    var copy = key
    defer { VaultSecrets.wipe(&copy) }
    var denial = Denial()
    let done = lock.held(within: lockWait) { () -> Bool in
      files.removeStrandedTemps()
      do {
        try store.deleteAll()
        files.removeIndex()
        try store.addKey(&copy, tag: KeyTag(activation: activation, connection: connection))
        try files.writeIndex(sealed)
        try store.addState(state)
        return true
      } catch {
        let outcome = deny(&denial)
        if outcome != .removed { revokeOwed = true }
        return false
      }
    }
    if denial.markerFailed { note(.storeFailed) }
    switch done {
    case nil: report.lockBusy = true
    case false?:
      fail(&report)
      if revokeOwed { retrySoon() }
    case true?:
      publishedIndex = index
      report.published = index.entries.count
    }
  }
}
