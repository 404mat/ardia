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
  case bound(String)
  case unavailable
  case malformed
}

public enum PublishDecision: String, Sendable, Equatable {
  case revoke
  case hold
  case activate
  case refresh
}

public enum LoginsRules {
  public static func decide(revokePending: Bool, provider: ProviderState, connection: String?, state: StateBinding, view: LoginsView) -> PublishDecision {
    if revokePending { return .revoke }
    guard let connection else { return .revoke }
    if provider == .off { return .revoke }
    switch state {
    case .malformed: return .revoke
    case .bound(let written) where written != connection: return .revoke
    case .unavailable: return .hold
    case .none, .bound: break
    }
    if provider == .unknown { return .hold }
    guard case .current = view else { return .hold }
    return state == .none ? .activate : .refresh
  }
}

public enum MirrorCount: String, Sendable {
  case storeFailed = "passwords_store_failed"
}

public struct PublishReport: Sendable, Equatable {
  public var decision: PublishDecision?
  public var published: Int = 0
  public var storeFailed: Int = 0
  public var superseded = false
  public var stale = false
  public var lockBusy = false
  public var leftOnPhone = false
  public var revokeAwaitingLock = false

  public init(decision: PublishDecision? = nil) {
    self.decision = decision
  }
}

public actor LoginsPublisher {
  public typealias KeySource = @Sendable () async -> Data?

  public static let appLockWait = 0.5

  private let store: any LoginStore
  private let files: LoginFiles
  private let lock: VaultLock?
  private let registry: any IdentityRegistry
  private let registersIdentities: Bool
  private let note: @Sendable (MirrorCount) -> Void
  private var epoch = 0
  private var latestSerial = Int.min
  private var publishedIndex: LoginIndex?
  private var revokeAwaitingLock = false
  private var cleanedAtLaunch = false

  public init(store: any LoginStore, files: LoginFiles, lock: VaultLock?, registry: any IdentityRegistry, registersIdentities: Bool = false, note: @escaping @Sendable (MirrorCount) -> Void = { _ in }) {
    self.store = store
    self.files = files
    self.lock = lock
    self.registry = registry
    self.registersIdentities = registersIdentities
    self.note = note
  }

  public var leftOnPhone: Bool { files.isOff }

  public func providerTurnedOff() {
    epoch += 1
  }

  public func binding() -> StateBinding {
    switch store.readState() {
    case .missing: return .none
    case .unavailable: return .unavailable
    case .malformed: return .malformed
    case .value(let state):
      switch store.keyTag() {
      case .unavailable: return .unavailable
      case .value(let tag) where tag == KeyTag(activation: state.activation, connection: state.connection): return .bound(state.connection)
      case .missing, .malformed, .value: return .malformed
      }
    }
  }

  public func publishedCount() -> Int {
    if let publishedIndex { return publishedIndex.entries.count }
    guard !files.isOff, case .value(let state) = store.readState(), let file = files.readIndex(state.publication), let index = LoginIndex.open(file, state: state) else { return 0 }
    publishedIndex = index
    return index.entries.count
  }

  @discardableResult
  public func run(_ inputs: LoginsInputs, key: KeySource) async -> PublishReport {
    var report = await pass(inputs, key: key)
    report.leftOnPhone = files.isOff
    report.revokeAwaitingLock = revokeAwaitingLock
    return report
  }

  private func pass(_ inputs: LoginsInputs, key: KeySource) async -> PublishReport {
    guard inputs.connection.serial >= latestSerial else {
      var report = PublishReport()
      report.stale = true
      return report
    }
    latestSerial = inputs.connection.serial
    if registersIdentities, !cleanedAtLaunch, binding() == .none {
      cleanedAtLaunch = true
      try? await registry.removeAll()
    }
    let decision = LoginsRules.decide(revokePending: files.isOff, provider: inputs.provider, connection: inputs.connection.id, state: binding(), view: inputs.view)
    var report = PublishReport(decision: decision)
    switch decision {
    case .revoke:
      _ = await revoke()
      return report
    case .hold:
      report.published = publishedCount()
      return report
    case .activate, .refresh:
      guard let connection = inputs.connection.id, LoginRecords.isConnection(connection), case .current(let offered) = inputs.view else { return report }
      let begun = epoch
      if decision == .activate {
        guard var password = await key() else {
          fail(&report)
          return report
        }
        defer { VaultSecrets.wipe(&password) }
        guard begun == epoch, inputs.connection.serial == latestSerial else {
          report.superseded = true
          return report
        }
        activate(offered, connection: connection, serial: inputs.connection.serial, key: &password, since: begun, report: &report)
      } else {
        refresh(offered, connection: connection, since: begun, report: &report)
      }
      if registersIdentities, !report.superseded, report.storeFailed == 0, begun == epoch {
        if (try? await registry.replace(with: offered.entries.map(LoginIdentity.init))) == nil { fail(&report) }
      }
      return report
    }
  }

  @discardableResult
  public func revoke(serial: Int) async -> Bool {
    latestSerial = max(latestSerial, serial)
    return await revoke()
  }

  @discardableResult
  public func revoke() async -> Bool {
    epoch += 1
    publishedIndex = nil
    let delete = { () -> Bool in (try? self.store.deleteAll()) != nil }
    let deleted: Bool
    if let locked = lock?.held(within: Self.appLockWait, delete) {
      deleted = locked
      revokeAwaitingLock = false
    } else {
      deleted = delete()
      revokeAwaitingLock = lock != nil
    }
    if deleted {
      try? files.clearOff()
      files.removeIndexes()
    } else {
      try? files.setOff()
    }
    if registersIdentities { try? await registry.removeAll() }
    return deleted
  }

  private func fail(_ report: inout PublishReport) {
    note(.storeFailed)
    report.storeFailed += 1
  }

  private func locked(_ report: inout PublishReport, _ body: () throws -> Void) {
    guard let lock else {
      do { try body() } catch { fail(&report) }
      return
    }
    let done = lock.held(within: Self.appLockWait) { () -> Bool in
      revokeAwaitingLock = false
      do {
        try body()
        return true
      } catch {
        return false
      }
    }
    switch done {
    case nil: report.lockBusy = true
    case false?: fail(&report)
    case true?: break
    }
  }

  private func activate(_ offered: OfferedLogins, connection: String, serial: Int, key: inout Data, since begun: Int, report: inout PublishReport) {
    let activation = UUID().uuidString
    let publication = UUID().uuidString
    let indexKey = SymmetricKey(size: .bits256)
    let index = LoginIndex(activation: activation, connection: connection, publication: publication, truncated: offered.truncated, entries: offered.entries)
    guard let sealed = index.sealed(with: indexKey) else {
      fail(&report)
      return
    }
    let state = LoginsState(activation: activation, connection: connection, serial: serial, publication: publication, digest: LoginRecords.digest(sealed), indexKey: indexKey.withUnsafeBytes { Data($0) })
    guard begun == epoch else {
      report.superseded = true
      return
    }
    var copy = key
    locked(&report) {
      try store.deleteAll()
      files.removeIndexes()
      try store.addKey(&copy, tag: KeyTag(activation: activation, connection: connection))
      try files.writeIndex(sealed, publication: publication)
      try store.addState(state)
    }
    VaultSecrets.wipe(&copy)
    if report.storeFailed == 0, !report.lockBusy {
      publishedIndex = index
      report.published = index.entries.count
    }
  }

  private func refresh(_ offered: OfferedLogins, connection: String, since begun: Int, report: inout PublishReport) {
    guard case .value(let state) = store.readState(), state.connection == connection else {
      fail(&report)
      return
    }
    if let publishedIndex, publishedIndex.activation == state.activation, publishedIndex.publication == state.publication,
       publishedIndex.entries == offered.entries, publishedIndex.truncated == offered.truncated, files.readIndex(state.publication).map({ LoginRecords.digest($0) == state.digest }) == true {
      report.published = publishedIndex.entries.count
      return
    }
    let publication = UUID().uuidString
    let index = LoginIndex(activation: state.activation, connection: connection, publication: publication, truncated: offered.truncated, entries: offered.entries)
    guard let sealed = index.sealed(with: SymmetricKey(data: state.indexKey)) else {
      fail(&report)
      return
    }
    var next = state
    next.publication = publication
    next.digest = LoginRecords.digest(sealed)
    guard begun == epoch else {
      report.superseded = true
      return
    }
    locked(&report) {
      try files.writeIndex(sealed, publication: publication)
      try store.updateState(next)
      files.removeIndexes(except: publication)
    }
    if report.storeFailed == 0, !report.lockBusy {
      publishedIndex = index
      report.published = index.entries.count
    }
  }
}
