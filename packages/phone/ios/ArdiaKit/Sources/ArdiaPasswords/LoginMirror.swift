import Foundation

public enum ProviderState: String, Sendable, Equatable, CaseIterable {
  case on
  case off
  case unknown
}

public enum LoginsView: Sendable, Equatable {
  case unread
  case current(LoginSet)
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

public enum VaultBinding: Sendable, Equatable {
  case empty
  case bound(String)
  case unbound
}

public enum LoginsDecision: String, Sendable, Equatable {
  case revoke
  case hold
  case reconcile
}

public enum LoginsRules {
  public static func decide(provider: ProviderState, connection: String?, vault: VaultBinding, view: LoginsView) -> LoginsDecision {
    guard let connection else { return .revoke }
    switch vault {
    case .unbound: return .revoke
    case .bound(let written) where written != connection: return .revoke
    case .bound, .empty: break
    }
    switch provider {
    case .off: return .revoke
    case .unknown: return .hold
    case .on: break
    }
    guard case .current = view else { return .hold }
    return .reconcile
  }
}

public protocol CleanupFlag: Sendable {
  func isPending() -> Bool
  func setPending(_ pending: Bool)
}

public struct DefaultsCleanupFlag: CleanupFlag, @unchecked Sendable {
  private let defaults: UserDefaults
  private let key: String

  public init(defaults: UserDefaults = .standard, key: String = "ArdiaLoginsIdentityCleanupPending") {
    self.defaults = defaults
    self.key = key
  }

  public func isPending() -> Bool { defaults.bool(forKey: key) }
  public func setPending(_ pending: Bool) { defaults.set(pending, forKey: key) }
}

public enum MirrorCount: String, Sendable {
  case openFailed = "passwords_open_failed"
  case storeFailed = "passwords_store_failed"
}

public struct MirrorReport: Sendable, Equatable {
  public var decision: LoginsDecision?
  public var live: Int = 0
  public var opened: Int = 0
  public var openFailed: Int = 0
  public var storeFailed: Int = 0
  public var superseded: Bool = false
  public var stale: Bool = false
  public var leftOnPhone: Bool = false

  public init(decision: LoginsDecision? = nil, live: Int = 0, opened: Int = 0, openFailed: Int = 0, storeFailed: Int = 0, superseded: Bool = false, stale: Bool = false, leftOnPhone: Bool = false) {
    self.decision = decision
    self.live = live
    self.opened = opened
    self.openFailed = openFailed
    self.storeFailed = storeFailed
    self.superseded = superseded
    self.stale = stale
    self.leftOnPhone = leftOnPhone
  }
}

public actor LoginMirror {
  public typealias Opener = @Sendable (LoginRecord) async -> Data?

  private let vault: any LoginVault
  private let registry: any IdentityRegistry
  private let lock: VaultLock?
  private let cleanup: any CleanupFlag
  private let registersIdentities: Bool
  private let note: @Sendable (MirrorCount) -> Void
  private let mostRecords: Int
  private var epoch = 0
  private var latestSerial = Int.min
  private var retriedCleanup = false
  public private(set) var revokeFailed = false

  public init(vault: any LoginVault, registry: any IdentityRegistry, lock: VaultLock?, cleanup: any CleanupFlag, registersIdentities: Bool = false, mostRecords: Int = LoginRecords.mostRecords, note: @escaping @Sendable (MirrorCount) -> Void = { _ in }) {
    self.vault = vault
    self.registry = registry
    self.lock = lock
    self.cleanup = cleanup
    self.registersIdentities = registersIdentities
    self.mostRecords = mostRecords
    self.note = note
  }

  public func liveCount() -> Int {
    guard let manifest = (try? vault.manifest()) ?? nil, let items = try? vault.items() else { return 0 }
    return items.filter(manifest.isLive).count
  }

  public func binding() -> VaultBinding {
    let manifest: MirrorManifest?
    do {
      manifest = try vault.manifest()
    } catch {
      return .unbound
    }
    if let manifest { return .bound(manifest.connection) }
    guard let items = try? vault.items() else { return .unbound }
    return items.isEmpty ? .empty : .unbound
  }

  @discardableResult
  public func run(_ inputs: LoginsInputs, open: Opener) async -> MirrorReport {
    var report = await pass(inputs, open: open)
    report.leftOnPhone = revokeFailed
    return report
  }

  private func pass(_ inputs: LoginsInputs, open: Opener) async -> MirrorReport {
    guard inputs.connection.serial >= latestSerial else { return MirrorReport(stale: true) }
    latestSerial = inputs.connection.serial
    if !retriedCleanup, cleanup.isPending() {
      retriedCleanup = true
      await removeIdentities()
      guard inputs.connection.serial == latestSerial else { return MirrorReport(stale: true) }
    }
    var decision = LoginsRules.decide(provider: inputs.provider, connection: inputs.connection.id, vault: binding(), view: inputs.view)
    var report = MirrorReport(decision: decision)
    if decision == .revoke {
      guard await revoke(), inputs.connection.serial == latestSerial else { return report }
      decision = LoginsRules.decide(provider: inputs.provider, connection: inputs.connection.id, vault: binding(), view: inputs.view)
      guard decision == .reconcile else { return report }
    }
    switch decision {
    case .revoke: return report
    case .hold:
      report.live = liveCount()
      return report
    case .reconcile:
      guard let connection = inputs.connection.id, case .current(let set) = inputs.view else { return report }
      return await reconcile(set, connection: connection, open: open, report: report)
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
    let held = binding() != .empty
    let removal = { () -> Bool in
      let deleted = (try? self.vault.deleteAllItems()) != nil
      return deleted && (try? self.vault.items())?.isEmpty == true
    }
    let itemsGone = lock?.held(removal) ?? removal()
    let manifestGone = (try? vault.removeManifest()) != nil
    revokeFailed = !(itemsGone && manifestGone)
    if held { cleanup.setPending(true) }
    if cleanup.isPending() { await removeIdentities() }
    return !revokeFailed
  }

  private func removeIdentities() async {
    if (try? await registry.removeAll()) != nil { cleanup.setPending(false) }
  }

  private func failed(_ report: inout MirrorReport, _ count: MirrorCount) {
    note(count)
    if count == .storeFailed { report.storeFailed += 1 } else { report.openFailed += 1 }
  }

  private func publish(_ manifest: MirrorManifest, since start: Int) -> Bool {
    guard start == epoch, manifest.encoded != nil else { return false }
    return (try? vault.writeManifest(manifest)) != nil
  }

  private func reconcile(_ set: LoginSet, connection: String, open: Opener, report start: MirrorReport) async -> MirrorReport {
    var report = start
    guard LoginRecords.isConnection(connection) else {
      failed(&report, .storeFailed)
      return report
    }
    let begun = epoch
    var manifest: MirrorManifest
    if case .bound = binding(), let stored = (try? vault.manifest()) ?? nil {
      manifest = stored
    } else {
      manifest = MirrorManifest(generation: Int.random(in: 1...Int(Int32.max)), connection: connection)
      guard publish(manifest, since: begun) else {
        failed(&report, .storeFailed)
        return report
      }
    }
    guard let items = try? vault.items() else {
      failed(&report, .storeFailed)
      return report
    }
    var live: [String: VaultItem] = [:]
    for item in items where manifest.isLive(item) { live[item.id] = item }

    let gone = live.values.filter(set.removes)
    if !gone.isEmpty {
      var next = manifest
      for item in gone { next.live[item.id] = nil }
      guard publish(next, since: begun) else {
        report.superseded = begun != epoch
        if !report.superseded { failed(&report, .storeFailed) }
        return report
      }
      manifest = next
      for item in gone {
        try? vault.delete(id: item.id, version: item.version)
        live[item.id] = nil
      }
      if registersIdentities { try? await registry.remove(gone.map(LoginIdentity.init)) }
    }

    var staged: [VaultItem] = []
    var added = 0
    for record in set.records {
      let current = live[record.id]
      if let current, current.sealedDigest == record.sealedDigest, current.profile == record.profile, current.owner == record.owner { continue }
      if current == nil, live.count + added >= mostRecords { continue }
      guard var plain = await open(record) else {
        failed(&report, .openFailed)
        continue
      }
      guard begun == epoch else {
        VaultSecrets.wipe(&plain)
        for item in staged { try? vault.delete(id: item.id, version: item.version) }
        report.superseded = true
        return report
      }
      report.opened += 1
      let version = UUID().uuidString
      let password = String(decoding: plain, as: UTF8.self)
      VaultSecrets.wipe(&plain)
      let item = VaultItem(id: record.id, version: version, owner: record.owner, origin: record.origin, username: record.username, profile: record.profile, sealedDigest: record.sealedDigest)
      guard item.isWellFormed, var secret = VaultSecrets.encode(VaultSecret(generation: manifest.generation, version: version, password: password)) else {
        failed(&report, .openFailed)
        continue
      }
      do {
        try vault.add(item, secret: &secret)
        staged.append(item)
        if current == nil { added += 1 }
      } catch {
        failed(&report, .storeFailed)
      }
    }

    if !staged.isEmpty {
      var next = manifest
      for item in staged { next.live[item.id] = LiveEntry(version: item.version, origin: item.origin) }
      guard publish(next, since: begun) else {
        for item in staged { try? vault.delete(id: item.id, version: item.version) }
        report.superseded = begun != epoch
        if !report.superseded { failed(&report, .storeFailed) }
        report.live = live.count
        return report
      }
      manifest = next
      for item in staged { live[item.id] = item }
    }

    guard begun == epoch else {
      report.superseded = true
      return report
    }
    for item in items where live[item.id]?.version != item.version {
      try? vault.delete(id: item.id, version: item.version)
    }
    if registersIdentities, begun == epoch, (try? await registry.replace(with: live.values.sorted { $0.id < $1.id }.map(LoginIdentity.init))) == nil {
      failed(&report, .storeFailed)
    }
    report.live = live.count
    return report
  }
}
