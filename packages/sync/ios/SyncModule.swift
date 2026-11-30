import AppKit
import ArdiaCore
import ExpoModulesCore

public class SyncModule: Module, SyncNative {
  private let state = KeyState()
  private let grant = RecoveryGrant { DeviceOwnerAttempt(reason: "show your sync recovery phrase", hiddenAnswer: SyncModule.hiddenReauth) }
  private let kits = TemporaryRecoveryKits()
  private let clipboard = ConcealedClipboard(pasteboard: SyncModule.testPasteboard ?? .general)
  private lazy var shares = RecoveryKitShares(grant: grant, kits: kits)
  private var observers: [(NotificationCenter, NSObjectProtocol)] = []
  private static let work = DispatchQueue(label: "ardia.sync", qos: .utility)

  static var queue: DispatchQueue { work }

  static func folderInfo(_ path: String?) -> [String: Any] {
    let url = path.map { URL(fileURLWithPath: $0, isDirectory: true) } ?? Self.defaultFolder
    var isDirectory: ObjCBool = false
    let exists = FileManager.default.fileExists(atPath: url.path, isDirectory: &isDirectory) && isDirectory.boolValue
    return [
      "path": url.path,
      "defaultPath": Self.defaultFolder.path,
      "iCloudAvailable": Self.testFolder != nil || SyncFolder.iCloudDriveAvailable,
      "inICloud": SyncFolder.isInICloudDrive(url),
      "exists": exists,
      "writable": exists && FileManager.default.isWritableFile(atPath: url.path),
      "hasSyncData": exists && SyncFolder.hasSyncData(url),
    ]
  }

  static func chooseFolder(_ current: String?, _ promise: Promise) {
    let panel = NSOpenPanel()
    panel.canChooseFiles = false
    panel.canChooseDirectories = true
    panel.canCreateDirectories = true
    panel.allowsMultipleSelection = false
    panel.prompt = "Use Folder"
    panel.message = "Choose a folder that syncs between your Macs, like one in iCloud Drive or Dropbox, or on a NAS or USB drive."
    if let current { panel.directoryURL = URL(fileURLWithPath: current, isDirectory: true) }
    panel.begin { response in promise.resolve(response == .OK ? panel.url?.path : nil) }
  }

  static func newDeviceId() -> String { SyncKeys.newFileId() }

  static var core: String { SyncKeys.backend }

  static func takeOpenFailures() -> [String: Int] { SyncKeys.takeOpenFailures() }

  static func deviceName() -> String { Host.current().localizedName ?? "This Mac" }

  func createPhrase(_ account: String) -> Bool {
    let entropy = RecoveryPhrase.generateEntropy()
    guard Self.keyStore.save(entropy, account: account) else { return false }
    self.setKey(entropy)
    return true
  }

  func enterPhrase(_ account: String, _ text: String, _ folder: String) throws -> [String: Any] {
    let entropy: Data
    do {
      entropy = try RecoveryPhrase.entropy(from: text)
    } catch let problem as RecoveryPhrase.Problem {
      switch problem {
      case .wordCount(let n): return ["error": "wordCount", "count": n]
      case .unknownWord(let word): return ["error": "unknownWord", "word": word]
      case .checksum: return ["error": "checksum"]
      }
    }
    let folderURL = URL(fileURLWithPath: folder, isDirectory: true)
    if !SyncVault(folder: folderURL, keys: SyncKeys(entropy: entropy)).chainExists() {
      return ["error": SyncFolder.hasSyncData(folderURL) ? "mismatch" : "noData"]
    }
    guard Self.keyStore.save(entropy, account: account) else { return ["error": "keychain"] }
    self.setKey(entropy)
    return ["ok": true]
  }

  func unlock(_ account: String) -> Bool {
    guard let entropy = Self.keyStore.load(account: account), entropy.count == 32 else { return false }
    self.setKey(entropy)
    return true
  }

  func forget(_ account: String) {
    Self.keyStore.delete(account: account)
    grant.changeKey {
      _ = state.replace(nil)
      return true
    }
    afterRevocation(.keyChanged)
  }

  func recoveryDisclosureSession() -> Double { Double(grant.session) }

  func revokeRecoveryGrant() {
    grant.revoke(.dismissed, announcing: false)
    afterRevocation(.dismissed)
  }

  func chainStatus(_ folder: String) throws -> String {
    let vault = try self.vault(folder)
    var isDirectory: ObjCBool = false
    guard FileManager.default.fileExists(atPath: folder, isDirectory: &isDirectory), isDirectory.boolValue else { return "unavailable" }
    return vault.chainExists() ? "ok" : "missing"
  }

  func createChain(_ folder: String) throws {
    try FileManager.default.createDirectory(at: URL(fileURLWithPath: folder, isDirectory: true), withIntermediateDirectories: true)
    try self.vault(folder).createChain()
  }

  func createChainInNewFolder(_ folder: String) throws {
    do { try self.vault(folder).createChainInNewFolder() } catch is SyncVault.FolderExists { throw Exception(name: "folderExists", description: "A folder is already there", code: "ERR_SYNC_FOLDER_EXISTS") }
  }

  private static func chainMissing() -> Exception { Exception(name: "chainMissing", description: "This device's data is gone from the sync folder", code: "ERR_SYNC_CHAIN_MISSING") }

  func write(_ folder: String, _ scope: String, _ payload: String) throws -> String {
    try self.ensureLocalStateReadable()
    let vault = try self.vault(folder)
    do {
      return try vault.write(scope: scope, payload: LegacyPasswords.restore(Data(payload.utf8), keys: vault.keys))
    } catch is SyncVault.ChainMissing {
      throw Self.chainMissing()
    }
  }

  func read(_ folder: String, _ scope: String, _ known: [String]) throws -> [String: Any] {
    let vault = try self.vault(folder)
    let listing: SyncVault.Listing
    do {
      listing = try vault.read(scope: scope, skipping: Set(known))
    } catch {
      guard vault.chainExists() else { throw Self.chainMissing() }
      throw Exception(name: "folderUnreadable", description: "The sync folder couldn't be read: \(error.localizedDescription)", code: "ERR_SYNC_FOLDER_UNREADABLE")
    }
    guard vault.chainExists() else { throw Self.chainMissing() }
    var files: [[String: Any]] = []
    var damaged: [[String: Any]] = listing.damaged.map { ["id": $0.id, "age": $0.age * 1000] }
    for file in listing.files {
      if let payload = LegacyPasswords.hide(file.payload, keys: vault.keys) {
        files.append(["id": file.id, "payload": payload])
      } else {
        damaged.append(["id": file.id, "age": 0])
      }
    }
    return ["files": files, "pending": listing.pending, "damaged": damaged, "present": listing.present]
  }

  func remove(_ folder: String, _ scope: String, _ ids: [String]) throws { try self.vault(folder).remove(scope: scope, ids: ids) }

  func deleteChain(_ folder: String) throws { try self.vault(folder).deleteChain() }

  func sealLocal(_ text: String) throws -> String {
    try self.ensureLocalStateReadable()
    guard let keys = self.state.keys else { throw Exception(name: "locked", description: "Sync isn't set up on this Mac.") }
    return try keys.seal(Data(text.utf8), scopeTag: "local", fileId: "state").base64EncodedString()
  }

  func openLocal(_ sealed: String) -> String? {
    guard let keys = self.state.keys, let data = Data(base64Encoded: sealed),
          let plain = try? keys.open(data, scopeTag: "local", fileId: "state") else { return nil }
    guard let json = LegacyPasswords.hide(plain, keys: keys) else {
      self.state.markLocalUnreadable()
      return nil
    }
    return json
  }

  func recoveryWords(_ session: Double, _ promise: Promise) {
    disclose(promise, session: session, committingOn: Self.work, render: { RecoveryPhrase.words(for: $0) }, commit: { words, _ in words })
  }

  func qrCode(_ session: Double, _ promise: Promise) {
    disclose(promise, session: session, committingOn: Self.work, render: { entropy -> String? in
      guard let image = RecoveryKit.qrCode(words: RecoveryPhrase.words(for: entropy)), let png = RecoveryKit.png(image) else { return nil }
      return "data:image/png;base64," + png.base64EncodedString()
    }, commit: { code, _ in code })
  }

  func recoveryKitPreview(_ width: Double) throws -> String? {
    guard width.isFinite, width >= 1, width <= Self.largestPreviewWidth else { return nil }
    _ = try self.words()
    return Self.preview(width: CGFloat(width))
  }

  func saveRecoveryKit(_ format: String, _ session: Double, _ promise: Promise) {
    guard let kind = RecoveryKitFormat(rawValue: format) else { return promise.reject("format", "A Recovery Kit is saved as a PDF or a text file.") }
    guard state.entropy != nil else { return promise.reject("locked", "Sync isn't set up on this Mac.") }
    guard let asked = RecoveryGrant.session(from: session), grant.isCurrent(session: asked) else { return promise.resolve(nil) }
    let panel = NSSavePanel()
    panel.nameFieldStringValue = kind.fileName
    panel.allowedContentTypes = [kind == .text ? .plainText : .pdf]
    panel.canCreateDirectories = true
    panel.begin { response in
      guard response == .OK, let url = panel.url, self.grant.isCurrent(session: asked) else { return promise.resolve(nil) }
      let destination: RecoveryKitDestination
      do {
        destination = try RecoveryKitDestination(chosen: url)
      } catch {
        return promise.reject(error)
      }
      self.disclose(promise, session: session, committingOn: Self.work, render: { entropy in
        try destination.stage(Self.kit(RecoveryPhrase.words(for: entropy), format: kind))
      }, commit: { staged, _ -> String? in
        try destination.commit(staged)
        return destination.path
      }, discard: { destination.discard($0) })
    }
  }

  func copyRecoveryKit(_ session: Double, _ promise: Promise) {
    disclose(promise, session: session, committingOn: .main, render: { entropy in
      try self.kits.write(Self.kit(RecoveryPhrase.words(for: entropy), format: .pdf), named: RecoveryKit.pdfName)
    }, commit: { url, _ -> Bool in
      self.clipboard.write(fileURL: url)
    }, discard: { self.kits.remove(containing: $0) }, after: { url, copied in
      if copied != true { self.kits.remove(containing: url) }
    })
  }

  func shareRecoveryKit(_ session: Double, _ promise: Promise) {
    var shown: (picker: NSSharingServicePicker, view: NSView, point: NSPoint)?
    disclose(promise, session: session, committingOn: .main, render: { entropy in
      try self.kits.write(Self.kit(RecoveryPhrase.words(for: entropy), format: .pdf), named: RecoveryKit.pdfName)
    }, commit: { url, epochs -> Bool in
      guard let window = NSApp.keyWindow ?? NSApp.windows.first(where: \.isVisible), let view = window.contentView else { return false }
      shown = (self.shares.picker(sharing: url, for: epochs), view, view.convert(window.mouseLocationOutsideOfEventStream, from: nil))
      return true
    }, discard: { self.kits.remove(containing: $0) }, after: { url, presented in
      guard presented == true, let shown else { return self.kits.remove(containing: url) }
      shown.picker.show(relativeTo: NSRect(origin: shown.point, size: .zero), of: shown.view, preferredEdge: .minY)
    })
  }

  func copyRecoveryPhrase(_ session: Double, _ promise: Promise) {
    disclose(promise, session: session, committingOn: .main, render: { RecoveryPhrase.words(for: $0).joined(separator: " ") }, commit: { phrase, _ -> Bool in
      self.clipboard.write(string: phrase)
    })
  }

  static func revealFolder(_ path: String) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path, isDirectory: true)]) }

  func readPasswords(_ engineProfile: String, _ promise: Promise) {
    DispatchQueue.main.async {
      ArdiaEngineBridge.callForSecretReply("ac_passwords_logins", profile: engineProfile, timeout: Self.loginsTimeout) { reply in
        promise.resolve(self.sealedLogins(reply))
      }
    }
  }

  func savePassword(_ engineProfile: String, _ origin: String, _ username: String, _ sealed: String, _ replaced: String, _ promise: Promise) {
    guard let keys = self.state.keys, let password = try? keys.openPassword(sealed, origin: origin, username: username) else {
      NSLog("[sync] a synced password didn't open for its login; not saving it")
      return promise.resolve(false)
    }
    let save = {
      ArdiaServices.savePassword(profile: engineProfile, origin: origin, username: username, password: password) { _, error in
        if let error { NSLog("[sync] saving a synced password: \(error)") }
        promise.resolve(error == nil)
      }
    }
    if replaced.isEmpty { return DispatchQueue.main.async(execute: save) }
    guard let expected = try? keys.openPassword(replaced, origin: origin, username: username) else {
      NSLog("[sync] the saved password a synced change replaces didn't open for its login; not saving it")
      return promise.resolve(false)
    }
    DispatchQueue.main.async {
      ArdiaServices.replacePassword(profile: engineProfile, origin: origin, username: username, password: password, expected: expected) { _, error in
        if let error { NSLog("[sync] replacing a saved password: \(error)") }
        promise.resolve(error == nil)
      }
    }
  }

  public func definition() -> ModuleDefinition {
    Name(Self.moduleName)

    Self.eventsDefinition

    OnCreate {
      SyncKeys.consentEpoch = { ArdiaEvents.consentEpoch }
      Self.work.async { TemporaryRecoveryKits.removeOrphans() }
      self.watchForRevocation()
    }

    OnDestroy {
      self.stopWatching()
      self.tearDown()
    }

    Self.folderInfoFunction

    Self.chooseFolderFunction

    Self.newDeviceIdFunction

    Self.coreConstant

    Self.takeOpenFailuresFunction

    Self.deviceNameFunction

    createPhraseFunction

    enterPhraseFunction

    unlockFunction

    forgetFunction

    chainStatusFunction

    createChainFunction

    createChainInNewFolderFunction

    writeFunction

    readFunction

    removeFunction

    deleteChainFunction

    sealLocalFunction

    openLocalFunction

    recoveryWordsFunction

    qrCodeFunction

    recoveryKitPreviewFunction

    saveRecoveryKitFunction

    copyRecoveryKitFunction

    shareRecoveryKitFunction

    copyRecoveryPhraseFunction

    recoveryDisclosureSessionFunction

    revokeRecoveryGrantFunction

    Self.revealFolderFunction

    readPasswordsFunction

    savePasswordFunction
  }

  private func disclose<Secret, Shown>(_ promise: Promise, session: Double, committingOn queue: DispatchQueue,
                                       render: @escaping (Data) throws -> Secret, commit: @escaping (Secret, RecoveryGrant.Epochs) throws -> Shown?,
                                       discard: @escaping (Secret) -> Void = { _ in }, after: @escaping (Secret, Shown?) -> Void = { _, _ in }) {
    guard state.entropy != nil else { return promise.reject("locked", "Sync isn't set up on this Mac.") }
    guard let session = RecoveryGrant.session(from: session) else { return promise.resolve(nil) }
    grant.confirm(session: session) { epochs in
      guard let epochs else { return promise.resolve(nil) }
      Self.work.async {
        guard let entropy = self.grant.disclose(epochs, { self.state.entropy }) ?? nil else { return promise.resolve(nil) }
        let secret: Secret
        do {
          secret = try render(entropy)
        } catch {
          return promise.reject(error)
        }
        queue.async {
          do {
            let handed: Shown?? = try self.grant.disclose(epochs) {
              let shown = try commit(secret, epochs)
              promise.resolve(shown)
              return shown
            }
            guard let shown = handed else {
              discard(secret)
              return promise.resolve(nil)
            }
            after(secret, shown)
          } catch {
            discard(secret)
            promise.reject(error)
          }
        }
      }
    }
  }

  private func setKey(_ entropy: Data?) {
    guard grant.changeKey({ state.replace(entropy) }) else { return }
    afterRevocation(.keyChanged)
  }

  private func revoke(_ reason: RecoveryGrant.Revocation) {
    grant.revoke(reason)
    afterRevocation(reason)
  }

  private func afterRevocation(_ reason: RecoveryGrant.Revocation) {
    let keyChanged = reason == .keyChanged
    if keyChanged { kits.removeAll() }
    onMain {
      self.shares.closeAll()
      if keyChanged { self.clipboard.expireNow() }
    }
  }

  private func tearDown() {
    grant.close()
    let clipboard = self.clipboard
    let shares = self.shares
    onMain {
      shares.closeAll()
      clipboard.expireNow()
    }
    kits.removeAll()
  }

  private func onMain(_ work: @escaping () -> Void) {
    if Thread.isMainThread { work() } else { DispatchQueue.main.async(execute: work) }
  }

  private func watchForRevocation() {
    grant.announceRevocations { [weak self] reason in self?.sendOnRecoveryRevoked(["reason": reason.rawValue]) }
    let distributed = DistributedNotificationCenter.default()
    observers.append((distributed, distributed.addObserver(forName: Self.screenLocked, object: nil, queue: nil) { [weak self] _ in self?.revoke(.locked) }))
    let workspace = NSWorkspace.shared.notificationCenter
    observers.append((workspace, workspace.addObserver(forName: NSWorkspace.sessionDidResignActiveNotification, object: nil, queue: nil) { [weak self] _ in self?.revoke(.locked) }))
    for sleep in [NSWorkspace.willSleepNotification, NSWorkspace.screensDidSleepNotification] {
      observers.append((workspace, workspace.addObserver(forName: sleep, object: nil, queue: nil) { [weak self] _ in self?.revoke(.slept) }))
    }
    observers.append((NotificationCenter.default, NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { [weak self] _ in
      self?.tearDown()
    }))
  }

  private func stopWatching() {
    for (center, observer) in observers { center.removeObserver(observer) }
    observers = []
  }

  private static let screenLocked = Notification.Name("com.apple.screenIsLocked")

  private static var testPasteboard: NSPasteboard? { LaunchConfig.shared.testValue("pasteboard").map { NSPasteboard(name: NSPasteboard.Name($0)) } }

  private static var hiddenReauth: Bool? { LaunchConfig.shared.background ? LaunchConfig.shared.testValue("reauth") == "granted" : nil }

  private func sealedLogins(_ reply: [String: Any]?) -> [[String: Any]]? {
    guard let keys = state.keys else { return nil }
    return SealedLogins.from(reply, seal: keys.sealPassword)
  }

  private func ensureLocalStateReadable() throws {
    if state.localUnreadable {
      throw Exception(name: "unreadable", description: "This Mac's sync state couldn't be read safely, so sync is paused to keep it.")
    }
  }

  private func vault(_ folder: String) throws -> SyncVault {
    guard let keys = state.keys else { throw Exception(name: "locked", description: "Sync isn't set up on this Mac.") }
    return SyncVault(folder: URL(fileURLWithPath: folder, isDirectory: true), keys: keys)
  }

  private func words() throws -> [String] {
    guard let entropy = state.entropy else { throw Exception(name: "locked", description: "Sync isn't set up on this Mac.") }
    return RecoveryPhrase.words(for: entropy)
  }

  private static func kit(_ words: [String], format: RecoveryKitFormat) -> Data {
    let device = Host.current().localizedName ?? "this Mac"
    switch format {
    case .text: return Data(RecoveryKit.text(words: words, created: Date(), device: device).utf8)
    case .pdf: return RecoveryKit.pdf(words: words, created: Date(), device: device)
    }
  }

  private static let largestPreviewWidth: Double = 4096

  private static let hiddenWords = Array(repeating: "••••••", count: 24)

  private static func preview(width: CGFloat) -> String? {
    let pdf = kit(hiddenWords, format: .pdf)
    guard let page = NSImage(data: pdf) else { return nil }
    let scale = (NSScreen.main?.backingScaleFactor ?? 2)
    let size = NSSize(width: width, height: width * page.size.height / page.size.width)
    guard let rep = NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: Int(size.width * scale), pixelsHigh: Int(size.height * scale),
                                     bitsPerSample: 8, samplesPerPixel: 4, hasAlpha: true, isPlanar: false,
                                     colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0) else { return nil }
    rep.size = size
    NSGraphicsContext.saveGraphicsState()
    NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: rep)
    NSColor.white.setFill()
    NSRect(origin: .zero, size: size).fill()
    page.draw(in: NSRect(origin: .zero, size: size))
    NSGraphicsContext.restoreGraphicsState()
    guard let png = rep.representation(using: .png, properties: [:]) else { return nil }
    return "data:image/png;base64," + png.base64EncodedString()
  }

  private static let dataDirectory = LaunchConfig.shared.dataDirectory.map { URL(fileURLWithPath: $0, isDirectory: true) }
  private static let testFolder = LaunchConfig.shared.instance("syncFolder").map { URL(fileURLWithPath: $0, isDirectory: true) }

  static var defaultFolder: URL {
    if let testFolder { return testFolder }
    if let dataDirectory { return dataDirectory.appendingPathComponent("Ardia Sync", isDirectory: true) }
    let folder = SyncFolder.iCloudDrive.appendingPathComponent("Ardia Sync", isDirectory: true)
    let legacy = SyncFolder.iCloudDrive.appendingPathComponent(LegacyName.syncFolderName, isDirectory: true)
    if !FileManager.default.fileExists(atPath: folder.path), SyncFolder.hasSyncData(legacy) { return legacy }
    return folder
  }

  static let keyStore: SyncKeyStore = dataDirectory.map { FileKeyStore(directory: $0) } ?? KeychainKeyStore()

  static let loginsTimeout = LaunchConfig.shared.testValue("loginsTimeout").flatMap(TimeInterval.init) ?? 30
}

private final class KeyState {
  private let lock = NSLock()
  private var _entropy: Data?
  private var _keys: SyncKeys?
  private var _localUnreadable = false

  func replace(_ entropy: Data?) -> Bool {
    lock.lock()
    defer { lock.unlock() }
    let changed = _entropy != entropy
    _entropy = entropy
    _keys = entropy.map(SyncKeys.init(entropy:))
    _localUnreadable = false
    return changed
  }

  func markLocalUnreadable() {
    lock.lock()
    defer { lock.unlock() }
    _localUnreadable = true
  }

  var localUnreadable: Bool {
    lock.lock()
    defer { lock.unlock() }
    return _localUnreadable
  }

  var entropy: Data? {
    lock.lock()
    defer { lock.unlock() }
    return _entropy
  }

  var keys: SyncKeys? {
    lock.lock()
    defer { lock.unlock() }
    return _keys
  }
}
