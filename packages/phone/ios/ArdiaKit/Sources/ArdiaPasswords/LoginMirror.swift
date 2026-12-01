import Foundation

public enum LoginsWanted: Sendable, Equatable {
  case off
  case unknown
  case on([LoginRecord])
}

public enum MirrorCount: String, Sendable {
  case openFailed = "passwords_open_failed"
  case storeFailed = "passwords_store_failed"
}

public struct MirrorReport: Sendable, Equatable {
  public var live: Int
  public var opened: Int
  public var openFailed: Int
  public var storeFailed: Int
}

public actor LoginMirror {
  public typealias Opener = @Sendable (LoginRecord) async -> Data?

  private let vault: any LoginVault
  private let registry: any IdentityRegistry
  private let note: @Sendable (MirrorCount) -> Void

  public init(vault: any LoginVault, registry: any IdentityRegistry, note: @escaping @Sendable (MirrorCount) -> Void = { _ in }) {
    self.vault = vault
    self.registry = registry
    self.note = note
  }

  public func liveCount() -> Int {
    guard let manifest = try? vault.manifest(), manifest.enabled, let items = try? vault.items() else { return 0 }
    return items.filter(manifest.isLive).count
  }

  @discardableResult
  public func run(_ wanted: LoginsWanted, open: Opener) async -> MirrorReport {
    switch wanted {
    case .off:
      await revoke()
      return MirrorReport(live: 0, opened: 0, openFailed: 0, storeFailed: 0)
    case .unknown:
      await repair()
      return MirrorReport(live: liveCount(), opened: 0, openFailed: 0, storeFailed: 0)
    case .on(let records):
      return await mirror(records, open: open)
    }
  }

  public func revoke() async {
    let previous = (try? vault.manifest()) ?? nil
    if previous?.enabled != true, (try? vault.items())?.isEmpty == true { return }
    let revoked = MirrorManifest(enabled: false, generation: (previous?.generation ?? 0) + 1, versions: [:])
    do {
      try vault.writeManifest(revoked)
    } catch {
      try? vault.removeManifest()
    }
    try? await registry.removeAll()
    try? vault.deleteAllItems()
    if (try? vault.items())?.isEmpty == true { try? vault.removeManifest() }
  }

  private func repair() async {
    let stored: MirrorManifest?
    do {
      stored = try vault.manifest()
    } catch {
      return
    }
    guard let manifest = stored else {
      guard let items = try? vault.items(), !items.isEmpty else {
        try? await registry.removeAll()
        return
      }
      await revoke()
      return
    }
    guard manifest.enabled else {
      if let items = try? vault.items(), !items.isEmpty { await revoke() } else { try? await registry.removeAll() }
      return
    }
    guard let items = try? vault.items() else { return }
    for item in items where !manifest.isLive(item) { try? vault.delete(id: item.id, version: item.version) }
    let live = items.filter(manifest.isLive)
    try? await registry.replace(with: live.map(LoginIdentity.init))
  }

  private func mirror(_ records: [LoginRecord], open: Opener) async -> MirrorReport {
    var report = MirrorReport(live: 0, opened: 0, openFailed: 0, storeFailed: 0)
    let stored: MirrorManifest?
    do {
      stored = try vault.manifest()
    } catch {
      note(.storeFailed)
      report.storeFailed += 1
      return report
    }
    var manifest = stored ?? MirrorManifest(enabled: false, generation: 0, versions: [:])
    if !manifest.enabled {
      try? await registry.removeAll()
      try? vault.deleteAllItems()
      manifest = MirrorManifest(enabled: true, generation: manifest.generation + 1, versions: [:])
      do {
        try vault.writeManifest(manifest)
      } catch {
        note(.storeFailed)
        report.storeFailed += 1
        return report
      }
    }
    guard let items = try? vault.items() else {
      note(.storeFailed)
      report.storeFailed += 1
      return report
    }
    var live: [String: VaultItem] = [:]
    for item in items where manifest.isLive(item) { live[item.id] = item }
    let wanted = Dictionary(records.map { ($0.id, $0) }, uniquingKeysWith: { first, _ in first })

    let gone = live.values.filter { wanted[$0.id] == nil }
    if !gone.isEmpty {
      for item in gone { manifest.versions[item.id] = nil }
      do {
        try vault.writeManifest(manifest)
        try? await registry.remove(gone.map(LoginIdentity.init))
        for item in gone {
          try? vault.delete(id: item.id, version: item.version)
          live[item.id] = nil
        }
      } catch {
        note(.storeFailed)
        report.storeFailed += 1
        return report
      }
    }

    var staged: [VaultItem] = []
    for record in records {
      let current = live[record.id]
      if let current, current.sealedDigest == record.sealedDigest, current.profile == record.profile { continue }
      guard var plain = await open(record) else {
        note(.openFailed)
        report.openFailed += 1
        continue
      }
      report.opened += 1
      let version = UUID().uuidString
      let password = String(decoding: plain, as: UTF8.self)
      VaultSecrets.wipe(&plain)
      guard var secret = VaultSecrets.encode(VaultSecret(generation: manifest.generation, version: version, password: password)) else {
        note(.openFailed)
        report.openFailed += 1
        continue
      }
      let item = VaultItem(id: record.id, version: version, origin: record.origin, username: record.username, profile: record.profile, sealedDigest: record.sealedDigest)
      do {
        try vault.add(item, secret: &secret)
        staged.append(item)
      } catch {
        note(.storeFailed)
        report.storeFailed += 1
      }
    }

    if !staged.isEmpty {
      var next = manifest
      for item in staged { next.versions[item.id] = item.version }
      do {
        try vault.writeManifest(next)
      } catch {
        for item in staged { try? vault.delete(id: item.id, version: item.version) }
        note(.storeFailed)
        report.storeFailed += 1
        report.live = live.count
        return report
      }
      manifest = next
      for item in staged {
        if let old = live[item.id] { try? vault.delete(id: old.id, version: old.version) }
        live[item.id] = item
      }
    }

    for item in items where !manifest.isLive(item) && live[item.id]?.version != item.version {
      try? vault.delete(id: item.id, version: item.version)
    }
    do {
      try await registry.replace(with: live.values.sorted { $0.id < $1.id }.map(LoginIdentity.init))
    } catch {
      note(.storeFailed)
      report.storeFailed += 1
    }
    report.live = live.count
    return report
  }
}
