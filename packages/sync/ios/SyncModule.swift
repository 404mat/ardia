import AppKit
import ArdiaCore
import ExpoModulesCore
import LocalAuthentication

public class SyncModule: Module, SyncNative {
  private let state = KeyState()
  private let owner = DeviceOwnerCheck()
  private let consentOwner = DeviceOwnerCheck()
  private let consent = PasswordSyncConsent(store: SyncModule.keyStore)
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
    self.state.set(entropy)
    self.consent.cancelQueued()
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
    self.state.set(entropy)
    self.consent.cancelQueued()
    return ["ok": true]
  }

  func unlock(_ account: String) -> Bool {
    guard let entropy = Self.keyStore.load(account: account), entropy.count == 32 else { return false }
    self.state.set(entropy)
    self.consent.cancelQueued()
    return true
  }

  func forget(_ account: String) {
    Self.keyStore.delete(account: account)
    self.state.set(nil)
    self.owner.revoke()
    self.consentOwner.revoke()
    self.consent.revokeAll()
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

  func recoveryWords(_ promise: Promise) { self.disclose(promise, on: Self.work) { try self.words() } }

  func qrCode(_ promise: Promise) {
    self.disclose(promise, on: Self.work) { () throws -> String? in
      guard let image = RecoveryKit.qrCode(words: try self.words()), let png = RecoveryKit.png(image) else { return nil }
      return "data:image/png;base64," + png.base64EncodedString()
    }
  }

  func recoveryKitPreview(_ width: Double) throws -> String? {
    _ = try self.words()
    return Self.preview(width: CGFloat(width))
  }

  func saveRecoveryKit(_ format: String, _ promise: Promise) {
    guard (try? self.words()) != nil else { return promise.reject("locked", "Sync isn't set up on this Mac.") }
    let panel = NSSavePanel()
    let text = format == "text"
    panel.nameFieldStringValue = text ? RecoveryKit.textName : RecoveryKit.pdfName
    panel.allowedContentTypes = [text ? .plainText : .pdf]
    panel.canCreateDirectories = true
    panel.begin { response in
      guard response == .OK, let url = panel.url else { return promise.resolve(nil) }
      self.disclose(promise, on: .main) { () throws -> String? in
        try Self.kit(try self.words(), text: text).write(to: url, options: [.atomic])
        return url.path
      }
    }
  }

  func copyRecoveryKit(_ promise: Promise) {
    self.disclose(promise, on: .main) { () throws -> Bool in
      let url = try self.temporaryKit()
      NSPasteboard.general.clearContents()
      NSPasteboard.general.writeObjects([url as NSURL])
      return true
    }
  }

  func shareRecoveryKit(_ promise: Promise) {
    self.disclose(promise, on: .main) { () throws -> Bool in
      guard let window = NSApp.keyWindow ?? NSApp.windows.first(where: \.isVisible), let view = window.contentView else { return false }
      let url = try self.temporaryKit()
      let point = view.convert(window.mouseLocationOutsideOfEventStream, from: nil)
      NSSharingServicePicker(items: [url]).show(relativeTo: NSRect(origin: point, size: .zero), of: view, preferredEdge: .minY)
      return true
    }
  }

  func copyRecoveryPhrase(_ promise: Promise) {
    self.disclose(promise, on: .main) { () throws -> Bool in
      let words = try self.words().joined(separator: " ")
      let pasteboard = NSPasteboard.general
      pasteboard.clearContents()
      pasteboard.declareTypes([.string, NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")], owner: nil)
      pasteboard.setString(words, forType: .string)
      pasteboard.setString("", forType: NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType"))
      return true
    }
  }

  static func revealFolder(_ path: String) { NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path, isDirectory: true)]) }

  func passwordSyncConsent(_ engineProfile: String, _ scope: String) -> Bool {
    guard let keys = state.keys else { return false }
    return consent.ticket(chain: keys.chainTag, profile: engineProfile, scope: scope) != nil
  }

  func grantPasswordSync(_ engineProfile: String, _ scope: String, _ promise: Promise) {
    guard let keys = state.keys, let binding = PasswordSyncConsent.binding(chain: keys.chainTag, profile: engineProfile, scope: scope) else {
      return promise.resolve(false)
    }
    if consent.ticket(binding) != nil { return promise.resolve(true) }
    consentOwner.confirm(reason: "sync your saved passwords") { granted in
      Self.work.async {
        guard granted, self.state.keys?.chainTag == keys.chainTag else { return promise.resolve(false) }
        promise.resolve(self.consent.grant(binding))
      }
    }
  }

  func revokePasswordSync(_ engineProfile: String, _ scope: String) {
    consent.revoke(profile: engineProfile, scope: scope)
  }

  func readPasswords(_ engineProfile: String, _ scope: String, _ promise: Promise) {
    guard let ticket = consentTicket(engineProfile, scope) else {
      NSLog("[sync] reading passwords: password sync isn't allowed for this profile here; not reading them")
      return promise.resolve(nil)
    }
    DispatchQueue.main.async {
      guard self.consent.holds(ticket) else { return promise.resolve(nil) }
      ArdiaEngineBridge.callForSecretReply("ac_passwords_logins", profile: engineProfile, timeout: Self.loginsTimeout) { reply in
        guard self.consent.holds(ticket) else {
          NSLog("[sync] reading passwords: password sync was turned off meanwhile; dropping the read")
          return promise.resolve(nil)
        }
        promise.resolve(self.sealedLogins(reply))
      }
    }
  }

  func savePassword(_ engineProfile: String, _ scope: String, _ origin: String, _ username: String, _ sealed: String, _ replaced: String, _ created: Double, _ promise: Promise) {
    guard let ticket = consentTicket(engineProfile, scope) else { return promise.resolve(Self.refused("saving")) }
    guard let keys = state.keys, let password = try? keys.openPassword(sealed, origin: origin, username: username) else {
      NSLog("[sync] a synced password didn't open for its login; not saving it")
      return promise.resolve(SyncedPasswordWrite.failed)
    }
    var expected: String?
    if !replaced.isEmpty {
      guard let opened = try? keys.openPassword(replaced, origin: origin, username: username) else {
        NSLog("[sync] the saved password a synced change replaces didn't open for its login; not saving it")
        return promise.resolve(SyncedPasswordWrite.failed)
      }
      expected = opened
    }
    write(ticket, engineProfile, op: expected == nil ? "insert" : "update", origin, username, password: password, expected: expected, created: created, promise)
  }

  func deletePassword(_ engineProfile: String, _ scope: String, _ origin: String, _ username: String, _ replaced: String, _ created: Double, _ promise: Promise) {
    guard let ticket = consentTicket(engineProfile, scope) else { return promise.resolve(Self.refused("deleting")) }
    guard let keys = state.keys, !replaced.isEmpty, let expected = try? keys.openPassword(replaced, origin: origin, username: username) else {
      NSLog("[sync] the saved password a synced deletion names didn't open for its login; not deleting it")
      return promise.resolve(SyncedPasswordWrite.failed)
    }
    write(ticket, engineProfile, op: "delete", origin, username, password: nil, expected: expected, created: created, promise)
  }

  public func definition() -> ModuleDefinition {
    Name(Self.moduleName)

    OnCreate {
      SyncKeys.consentEpoch = { ArdiaEvents.consentEpoch }
      Self.work.async { Self.removeTemporaryKits() }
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

    Self.revealFolderFunction

    passwordSyncConsentFunction

    grantPasswordSyncFunction

    revokePasswordSyncFunction

    readPasswordsFunction

    savePasswordFunction

    deletePasswordFunction
  }

  private func disclose<T>(_ promise: Promise, on queue: DispatchQueue, _ reveal: @escaping () throws -> T?) {
    guard (try? words()) != nil else { return promise.reject("locked", "Sync isn't set up on this Mac.") }
    owner.confirm(reason: "show your sync recovery phrase") { granted in
      queue.async {
        guard granted else { return promise.resolve(nil) }
        do {
          promise.resolve(try reveal())
        } catch {
          promise.reject(error)
        }
      }
    }
  }

  private func consentTicket(_ engineProfile: String, _ scope: String) -> PasswordSyncConsent.Ticket? {
    guard let keys = state.keys else { return nil }
    return consent.ticket(chain: keys.chainTag, profile: engineProfile, scope: scope)
  }

  private static func refused(_ doing: String) -> String {
    NSLog("[sync] %@ a synced password: password sync isn't allowed for this profile here", doing)
    return SyncedPasswordWrite.failed
  }

  private func write(_ ticket: PasswordSyncConsent.Ticket, _ engineProfile: String, op: String, _ origin: String, _ username: String,
                     password: String?, expected: String?, created: Double, _ promise: Promise) {
    DispatchQueue.main.async {
      guard self.consent.holds(ticket) else { return promise.resolve(Self.refused("writing")) }
      ArdiaServices.writeSyncedPassword(profile: engineProfile, op: op, origin: origin, username: username, password: password,
                                        expected: expected, created: created) { _, error in
        promise.resolve(SyncedPasswordWrite.of(error))
      }
    }
  }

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

  private static func kit(_ words: [String], text: Bool) -> Data {
    let device = Host.current().localizedName ?? "this Mac"
    return text ? Data(RecoveryKit.text(words: words, created: Date(), device: device).utf8)
      : RecoveryKit.pdf(words: words, created: Date(), device: device)
  }

  private static let temporaryKitFolder = FileManager.default.temporaryDirectory.appendingPathComponent("Ardia Recovery Kit", isDirectory: true)

  private static func removeTemporaryKits() {
    try? FileManager.default.removeItem(at: temporaryKitFolder)
  }

  private func temporaryKit() throws -> URL {
    let dir = Self.temporaryKitFolder
    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o700])
    let url = dir.appendingPathComponent(RecoveryKit.pdfName)
    try Self.kit(try words(), text: false).write(to: url, options: [.atomic])
    return url
  }

  private static let hiddenWords = Array(repeating: "••••••", count: 24)

  private static func preview(width: CGFloat) -> String? {
    let pdf = kit(hiddenWords, text: false)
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

  func set(_ entropy: Data?) {
    lock.lock()
    defer { lock.unlock() }
    _entropy = entropy
    _keys = entropy.map(SyncKeys.init(entropy:))
    _localUnreadable = false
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

private final class DeviceOwnerCheck {
  private static let validity: UInt64 = 60 * NSEC_PER_SEC
  private let lock = NSLock()
  private var grantedAt: UInt64?
  private var waiting: [(Bool) -> Void]?

  private static var now: UInt64 { clock_gettime_nsec_np(CLOCK_MONOTONIC) }

  func revoke() {
    lock.lock()
    grantedAt = nil
    lock.unlock()
  }

  func confirm(reason: String, then done: @escaping (Bool) -> Void) {
    lock.lock()
    if let grantedAt, Self.now - grantedAt < Self.validity {
      lock.unlock()
      return done(true)
    }
    if waiting != nil {
      waiting?.append(done)
      lock.unlock()
      return
    }
    waiting = [done]
    lock.unlock()
    Self.evaluate(reason) { granted in
      self.lock.lock()
      if granted { self.grantedAt = Self.now }
      let everyone = self.waiting ?? []
      self.waiting = nil
      self.lock.unlock()
      everyone.forEach { $0(granted) }
    }
  }

  private static func evaluate(_ reason: String, _ done: @escaping (Bool) -> Void) {
    let config = LaunchConfig.shared
    if config.background {
      let granted = config.testValue("reauth") == "granted"
      NSLog("[sync] device owner check (%@) in a hidden test instance, no prompt: %@", reason, granted ? "granted" : "denied")
      return done(granted)
    }
    let context = LAContext()
    var problem: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem) else {
      NSLog("[sync] device owner check unavailable: %@", problem?.localizedDescription ?? "unknown")
      return done(false)
    }
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { granted, _ in
      withExtendedLifetime(context) { done(granted) }
    }
  }
}
