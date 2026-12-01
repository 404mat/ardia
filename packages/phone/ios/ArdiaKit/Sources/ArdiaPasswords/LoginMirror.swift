import Foundation

public enum LoginsWanted: Sendable, Equatable {
  case off
  case unknown
  case on(LoginSet)
}

public enum MirrorCount: String, Sendable {
  case openFailed = "passwords_open_failed"
  case storeFailed = "passwords_store_failed"
}

public struct MirrorReport: Sendable, Equatable {
  public var live: Int = 0
  public var opened: Int = 0
  public var openFailed: Int = 0
  public var storeFailed: Int = 0
  public var superseded: Bool = false

  public init(live: Int = 0, opened: Int = 0, openFailed: Int = 0, storeFailed: Int = 0, superseded: Bool = false) {
    self.live = live
    self.opened = opened
    self.openFailed = openFailed
    self.storeFailed = storeFailed
    self.superseded = superseded
  }
}

public actor LoginMirror {
  public typealias Opener = @Sendable (LoginRecord) async -> Data?

  private let vault: any LoginVault
  private let registry: any IdentityRegistry
  private let registersIdentities: Bool
  private let note: @Sendable (MirrorCount) -> Void
  private let mostRecords: Int
  private var epoch = 0

  public init(vault: any LoginVault, registry: any IdentityRegistry, registersIdentities: Bool = false, mostRecords: Int = LoginRecords.mostRecords, note: @escaping @Sendable (MirrorCount) -> Void = { _ in }) {
    self.mostRecords = mostRecords
    self.vault = vault
    self.registry = registry
    self.registersIdentities = registersIdentities
    self.note = note
  }

  public func liveCount() -> Int {
    guard let stored = try? vault.manifest(), stored.enabled, let items = try? vault.items() else { return 0 }
    return items.filter(stored.isLive).count
  }

  @discardableResult
  public func run(_ wanted: LoginsWanted, open: Opener) async -> MirrorReport {
    switch wanted {
    case .off:
      _ = await revoke()
      return MirrorReport()
    case .unknown:
      await repair()
      return MirrorReport(live: liveCount())
    case .on(let set):
      return await mirror(set, open: open)
    }
  }

  @discardableResult
  public func disable() -> Bool {
    epoch += 1
    let stored: MirrorManifest?
    do {
      stored = try vault.manifest()
    } catch {
      return (try? vault.removeManifest()) != nil
    }
    guard let stored, stored.enabled else { return true }
    let off = MirrorManifest(enabled: false, generation: stored.generation + 1, connection: stored.connection, registered: stored.registered, versions: [:])
    if (try? vault.writeManifest(off)) != nil { return true }
    return (try? vault.removeManifest()) != nil
  }

  @discardableResult
  public func revoke() async -> Bool {
    let disabled = disable()
    let stored = (try? vault.manifest()) ?? nil
    let registered = stored?.registered ?? false
    if stored == nil, (try? vault.items())?.isEmpty == true { return disabled }
    let identitiesCleared = (try? await registry.removeAll()) != nil
    if ((try? vault.manifest()) ?? nil)?.enabled == true { return false }
    try? vault.deleteAllItems()
    let itemsGone = (try? vault.items())?.isEmpty == true
    if itemsGone, identitiesCleared || !registered { try? vault.removeManifest() }
    return disabled && itemsGone
  }

  private func repair() async {
    let stored: MirrorManifest?
    do {
      stored = try vault.manifest()
    } catch {
      return
    }
    guard let stored, stored.enabled else {
      if stored != nil || (try? vault.items())?.isEmpty == false { await revoke() }
      return
    }
    guard let items = try? vault.items() else { return }
    for item in items where !stored.isLive(item) { try? vault.delete(id: item.id, version: item.version) }
    if registersIdentities, stored.registered { try? await registry.replace(with: items.filter(stored.isLive).map(LoginIdentity.init)) }
  }

  private func stillCurrent(_ held: MirrorManifest, since start: Int) -> Bool {
    start == epoch && ((try? vault.manifest()) ?? nil) == held
  }

  private func failed(_ report: inout MirrorReport, _ count: MirrorCount) {
    note(count)
    if count == .storeFailed { report.storeFailed += 1 } else { report.openFailed += 1 }
  }

  private func mirror(_ set: LoginSet, open: Opener) async -> MirrorReport {
    var report = MirrorReport()
    guard LoginRecords.isConnection(set.connection) else {
      failed(&report, .storeFailed)
      return report
    }
    var stored: MirrorManifest?
    do {
      stored = try vault.manifest()
    } catch {
      failed(&report, .storeFailed)
      return report
    }
    if let current = stored, current.enabled, current.connection != set.connection {
      guard await revoke() else {
        failed(&report, .storeFailed)
        return report
      }
      stored = (try? vault.manifest()) ?? nil
    }
    let start = epoch
    var manifest: MirrorManifest
    if let current = stored, current.enabled {
      manifest = current
    } else {
      if stored?.registered == true { try? await registry.removeAll() }
      try? vault.deleteAllItems()
      guard start == epoch else {
        report.superseded = true
        return report
      }
      manifest = MirrorManifest(enabled: true, generation: (stored?.generation ?? 0) + 1, connection: set.connection, versions: [:])
      do {
        try vault.writeManifest(manifest)
      } catch {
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

    let gone = live.values.filter { !set.keeps($0) }
    if !gone.isEmpty {
      var next = manifest
      for item in gone { next.versions[item.id] = nil }
      guard stillCurrent(manifest, since: start), (try? vault.writeManifest(next)) != nil else {
        report.superseded = start != epoch
        if !report.superseded { failed(&report, .storeFailed) }
        return report
      }
      manifest = next
      if manifest.registered { try? await registry.remove(gone.map(LoginIdentity.init)) }
      for item in gone {
        try? vault.delete(id: item.id, version: item.version)
        live[item.id] = nil
      }
    }

    let ordered = set.records.filter { live[$0.id] != nil } + set.records.filter { live[$0.id] == nil }
    var staged: [VaultItem] = []
    for record in ordered.prefix(mostRecords) {
      if let current = live[record.id], current.sealedDigest == record.sealedDigest, current.profile == record.profile, current.owner == record.owner { continue }
      guard var plain = await open(record) else {
        failed(&report, .openFailed)
        continue
      }
      guard start == epoch else {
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
      } catch {
        failed(&report, .storeFailed)
      }
    }

    if !staged.isEmpty {
      var next = manifest
      for item in staged { next.versions[item.id] = item.version }
      guard stillCurrent(manifest, since: start), (try? vault.writeManifest(next)) != nil else {
        for item in staged { try? vault.delete(id: item.id, version: item.version) }
        report.superseded = start != epoch
        if !report.superseded { failed(&report, .storeFailed) }
        report.live = live.count
        return report
      }
      manifest = next
      for item in staged {
        if let old = live[item.id] { try? vault.delete(id: old.id, version: old.version) }
        live[item.id] = item
      }
    }

    for item in items where live[item.id]?.version != item.version {
      try? vault.delete(id: item.id, version: item.version)
    }
    if registersIdentities, stillCurrent(manifest, since: start) {
      var marked = manifest
      marked.registered = true
      if marked == manifest || (try? vault.writeManifest(marked)) != nil {
        manifest = marked
        if (try? await registry.replace(with: live.values.sorted { $0.id < $1.id }.map(LoginIdentity.init))) == nil { failed(&report, .storeFailed) }
      }
    }
    report.live = live.count
    return report
  }
}
