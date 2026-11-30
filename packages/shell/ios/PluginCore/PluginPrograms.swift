import CryptoKit
import Darwin
import Foundation

struct PluginProgram: Equatable {
  let name: String
  let path: String
}

struct ProgramPlaces {
  static let systemDirs = ["/usr/bin", "/bin", "/usr/sbin", "/sbin", "/opt/homebrew/bin", "/usr/local/bin"]

  let store: String
  let binDir: String
  var shadowable: [String] = ProgramPlaces.systemDirs

  func pluginStore(_ plugin: String) -> String { (store as NSString).appendingPathComponent(plugin) }
}

struct ProgramsLinked: Equatable {
  let version: String
  let fresh: Bool
  let linked: [String]
  let refusals: [String: LinkRefusal]
  var adoption: LegacyAdoption = .none
  var kept: String? = nil

  var refused: [String: String] { refusals.mapValues(\.reason) }
  var causes: [String: String] { refusals.mapValues(\.cause.rawValue) }

  var adopted: Bool { adoption == .adopted }
  var adoptBusy: Bool { adoption == .busy }
}

enum PluginPrograms {
  static let currentName = "current"
  static let previousName = "previous"
  static let leasesName = ".leases"
  static let afterUpdateMarker = ".after-update"
  static let afterUpdateClaim = ".after-update-claim"
  static let caches = "__pycache__"
  private static let reserved: Set<String> = [leasesName, afterUpdateMarker, afterUpdateClaim]
  private static let namePattern = try! NSRegularExpression(pattern: "\\A[a-z0-9][a-z0-9-]{0,39}\\z")
  private static let versionCharacters = CharacterSet(charactersIn: "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789.-")

  static func folded(_ name: String) -> String {
    name.decomposedStringWithCanonicalMapping.folding(options: .caseInsensitive, locale: nil)
  }

  static func isReserved(_ name: String) -> Bool {
    reserved.contains(folded(name))
  }

  static func isName(_ name: String) -> Bool {
    namePattern.firstMatch(in: name, range: NSRange(name.startIndex..., in: name)) != nil
  }

  static func versionFolderName(version: String?, digest: String) -> String {
    "\(versionBase(version))-\(digest)"
  }

  static func legacyVersionFolderName(version: String?, approved: String) -> String {
    "\(versionBase(version))-\(approved.prefix(12))"
  }

  private static func versionBase(_ version: String?) -> String {
    let kept = String(String.UnicodeScalarView((version ?? "").unicodeScalars.filter { versionCharacters.contains($0) }.prefix(48)))
    let trimmed = String(kept.drop(while: { $0 == "." || $0 == "-" }))
    return trimmed.isEmpty ? "0.0.0" : trimmed
  }

  static func isDigest(_ text: String) -> Bool {
    text.utf8.count == 64 && text.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x66).contains($0) }
  }

  static func storeNames(_ pluginStore: String, version: String?, digest: String, approved: String) -> [String] {
    let entries = ((try? FileManager.default.contentsOfDirectory(atPath: pluginStore)) ?? []).sorted()
    return [versionFolderName(version: version, digest: digest), legacyVersionFolderName(version: version, approved: approved)].flatMap { base in
      [base] + entries.filter { $0.hasPrefix(base + "-r") }
    }
  }

  static func install(
    plugin: String, from folder: OpenedFolder, approved: String, version: String?, programs: [PluginProgram], places: ProgramPlaces,
    expectedDigest: String, mismatch: String = PluginPrograms.downloadMismatch, adoption: LegacyInstall? = nil, fallback: ProgramFallback? = nil
  ) -> Result<ProgramsLinked, FolderRefusal> {
    guard isDigest(expectedDigest) else { return .failure(FolderRefusal(reason: "its files have no approved digest", cause: .mismatch)) }
    guard Set(programs.map(\.name)).count == programs.count else { return .failure(FolderRefusal(reason: "it names the same program twice")) }
    guard let lock = lock(plugin, places) else { return .failure(FolderRefusal(reason: "its program folder couldn't be locked")) }
    defer { close(lock) }
    let keeps = { (version: String) -> Bool in
      fallback.map { currentIsTrusted(version, plugin: plugin, programs: programs, places: places, trusted: $0.trusted, bundledDigests: $0.bundledDigests) } ?? true
    }
    let settle = { (refusal: FolderRefusal, bin: Result<BinFolder, LinkRefusal>?) -> Result<ProgramsLinked, FolderRefusal> in
      guard let fallback else { return .failure(refusal) }
      let check = dropCurrentLocked(plugin: plugin, programs: programs, places: places, trusted: fallback.trusted, bundledDigests: fallback.bundledDigests, heldBin: bin)
      return .failure(check == .stuck ? FolderRefusal(reason: "\(refusal.reason), \(stuckOnPath)", cause: refusal.cause) : refusal)
    }
    guard let pluginStore = realFolder(places.pluginStore(plugin), creating: true) else {
      return settle(FolderRefusal(reason: "its program folder (\(places.pluginStore(plugin))) isn't a folder you own"), nil)
    }
    guard hasPrivateAncestry(pluginStore) else {
      return settle(FolderRefusal(reason: "its program folder (\(pluginStore)) is inside a folder other users can change"), nil)
    }
    let base = versionFolderName(version: version, digest: expectedDigest)
    var name = base
    var fresh = false
    let reusable = storeNames(pluginStore, version: version, digest: expectedDigest, approved: approved)
    if let found = reusable.first(where: { holdsApproved((pluginStore as NSString).appendingPathComponent($0), folderId: folder.id, approved: approved, programs: programs, expectedDigest: expectedDigest) }) {
      name = found
    } else {
      var info = stat()
      if lstat((pluginStore as NSString).appendingPathComponent(base), &info) == 0 { name = "\(base)-r\(String(UInt32.random(in: 0...UInt32.max), radix: 36))" }
      let target = (pluginStore as NSString).appendingPathComponent(name)
      switch stage(folder, into: pluginStore, target: target, approved: approved, programs: programs, expectedDigest: expectedDigest, mismatch: mismatch) {
      case .failure(let refusal): return settle(refusal, nil)
      case .success(let staged):
        guard renamex_np(staged, target, UInt32(RENAME_EXCL)) == 0 else {
          let reason = "its programs couldn't be put in place (\(String(cString: strerror(errno))))"
          discard(staged)
          return settle(FolderRefusal(reason: reason), nil)
        }
        fresh = true
      }
    }
    let legacy = adoption.map { lockLegacy($0, plugin: plugin, places: places) }
    defer { legacy?.release() }
    if legacy?.outcome == .busy {
      return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: [:], adoption: .busy))
    }
    let before = linkTarget((pluginStore as NSString).appendingPathComponent(currentName))
    let replacing = before.map { $0 != name && isRealFolder((pluginStore as NSString).appendingPathComponent($0)) } ?? false
    let adoptTarget = { (program: PluginProgram) -> String? in
      adoption?.program == program.name && legacy?.held == true ? adoption.map(legacyLauncherPath) : nil
    }
    let deadLegacyLauncher = { (program: PluginProgram) -> String? in
      adoption?.program == program.name && legacy?.outcome == LegacyAdoption.none ? adoption.map(legacyLauncherPath) : nil
    }
    guard let binHeld = binLock(places) else {
      var refusals: [String: LinkRefusal] = [:]
      for program in programs { refusals[program.name] = LinkRefusal(reason: "\(places.binDir) couldn't be locked", cause: .busy) }
      guard replacing, let before else { return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: refusals)) }
      if keeps(before) { return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: refusals, kept: before)) }
      guard severCurrentLocked(plugin: plugin, programs: programs, places: places, heldBin: noBin) != .stuck else {
        return .failure(FolderRefusal(reason: "\(places.binDir) couldn't be locked, \(stuckOnPath)"))
      }
      return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: refusals))
    }
    defer { close(binHeld) }
    let bin = openBin(places, creating: true)
    let openedBin = try? bin.get()
    if replacing, let before {
      var held: [String: LinkRefusal] = [:]
      for program in programs {
        if let problem = linkProblem(program, plugin: plugin, places: places, bin: bin, adoptTarget: adoptTarget(program), deadLegacyLauncher: deadLegacyLauncher(program)) { held[program.name] = problem }
      }
      if !held.isEmpty {
        if keeps(before) { return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: held, kept: before)) }
        guard severCurrentLocked(plugin: plugin, programs: programs, places: places, heldBin: bin) != .stuck else {
          return .failure(FolderRefusal(reason: "\(held.values.first?.reason ?? "a program was refused"), \(stuckOnPath)"))
        }
        return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: held))
      }
    }
    let snapshot = Dictionary(programs.map { ($0.name, openedBin?.targetBytes($0.name)) }, uniquingKeysWith: { first, _ in first })
    guard swapLink(in: pluginStore, named: currentName, to: name) else {
      return settle(FolderRefusal(reason: "its programs couldn't be switched to the new version"), bin)
    }
    var linked: [String] = []
    var refusals: [String: LinkRefusal] = [:]
    var outcome: LegacyAdoption = legacy?.outcome == .failed ? .failed : .none
    for program in programs {
      if let problem = link(program, plugin: plugin, places: places, bin: bin, adoptTarget: adoptTarget(program), deadLegacyLauncher: deadLegacyLauncher(program)) { refusals[program.name] = problem } else { linked.append(program.name) }
    }
    let refused = refusals.mapValues(\.reason)
    if replacing, !refused.isEmpty, let before {
      let keepBefore = keeps(before)
      var restored = keepBefore ? swapLink(in: pluginStore, named: currentName, to: before) : true
      for name in linked {
        guard let openedBin else {
          restored = false
          continue
        }
        if let target = snapshot[name] ?? nil {
          if openedBin.targetBytes(name) != target && !openedBin.swap(name, toBytes: target) { restored = false }
        } else if !openedBin.remove(name) {
          restored = false
        }
      }
      if !keepBefore && severCurrentLocked(plugin: plugin, programs: programs, places: places, heldBin: bin) == .stuck { restored = false }
      guard restored else {
        let lost = keepBefore ? "and the earlier version couldn't be put back on PATH" : stuckOnPath
        return .failure(FolderRefusal(reason: "\(refused.values.first ?? "a program was refused"), \(lost)"))
      }
      return .success(ProgramsLinked(version: name, fresh: fresh, linked: [], refusals: refusals, kept: keepBefore ? before : nil))
    }
    if let before, before != name { _ = swapLink(in: pluginStore, named: previousName, to: before) }
    if let openedBin { _ = unlinkOthers(plugin: plugin, keeping: Set(programs.map(\.name)), places: places, in: openedBin) }
    sweepLocked(plugin: plugin, places: places, keepCurrent: true)
    if let legacy, let entry = adoption, legacy.held, linked.contains(entry.program) { outcome = adoptLegacyLocked(legacy, plugin: plugin, places: places, entry: entry) }
    return .success(ProgramsLinked(version: name, fresh: fresh, linked: linked, refusals: refusals, adoption: outcome))
  }

  static let stuckOnPath = "and the programs it left on PATH couldn't be taken off"

  @discardableResult
  static func withdraw(plugin: String, programs: [String], places: ProgramPlaces, keepCopy: Bool = false) -> Bool {
    guard let lock = lock(plugin, places) else { return false }
    defer { close(lock) }
    if keepCopy { return unlinkAll(plugin: plugin, places: places) }
    return withdrawLocked(plugin: plugin, programs: programs, places: places)
  }

  private static func unlinkAll(plugin: String, places: ProgramPlaces) -> Bool {
    guard let bin = binLock(places) else { return false }
    defer { close(bin) }
    switch openBin(places) {
    case .success(let opened): return unlinkOthers(plugin: plugin, keeping: [], places: places, in: opened)
    case .failure: return !FileManager.default.fileExists(atPath: places.binDir)
    }
  }

  private static func withdrawLocked(plugin: String, programs: [String], places: ProgramPlaces) -> Bool {
    var clean = unlinkAll(plugin: plugin, places: places)
    let pluginStore = places.pluginStore(plugin)
    guard isRealFolder(pluginStore) else { return clean }
    var info = stat()
    for link in [currentName, previousName] {
      let path = (pluginStore as NSString).appendingPathComponent(link)
      if linkTarget(path) != nil { unlink(path) } else { discard(path) }
      if lstat(path, &info) == 0 || errno != ENOENT { clean = false }
    }
    sweepLocked(plugin: plugin, places: places, keepCurrent: false)
    return clean
  }

  static func remove(plugin: String, programs: [String], places: ProgramPlaces) -> Bool {
    guard let lock = lock(plugin, places) else { return false }
    defer { close(lock) }
    guard withdrawLocked(plugin: plugin, programs: programs, places: places) else { return false }
    let pluginStore = places.pluginStore(plugin)
    guard isRealFolder(pluginStore) else { return true }
    let left = (try? FileManager.default.contentsOfDirectory(atPath: pluginStore)) ?? []
    guard left.allSatisfy({ $0.hasPrefix(".") }) else { return false }
    discard(pluginStore)
    return true
  }

  static func sweep(plugin: String, places: ProgramPlaces, keepCurrent: Bool) {
    guard let lock = lock(plugin, places) else { return }
    defer { close(lock) }
    sweepLocked(plugin: plugin, places: places, keepCurrent: keepCurrent)
  }

  static func isCurrent(plugin: String, version: String, places: ProgramPlaces) -> Bool {
    linkTarget((places.pluginStore(plugin) as NSString).appendingPathComponent(currentName)) == version
  }

  static func shouldRunAfterUpdate(_ linked: ProgramsLinked, plugin: String, places: ProgramPlaces) -> Bool {
    !linked.adoptBusy && needsAfterUpdate(plugin: plugin, version: linked.version, places: places)
  }

  static func needsAfterUpdate(plugin: String, version: String, places: ProgramPlaces) -> Bool {
    let folder = (places.pluginStore(plugin) as NSString).appendingPathComponent(version)
    var info = stat()
    return isRealFolder(folder) && lstat((folder as NSString).appendingPathComponent(afterUpdateMarker), &info) != 0
  }

  static func whileCurrent<T>(plugin: String, version: String, places: ProgramPlaces, _ body: () -> T) -> T? {
    guard let held = lock(plugin, places) else { return nil }
    defer { close(held) }
    return isCurrent(plugin: plugin, version: version, places: places) ? body() : nil
  }

  static func claimAfterUpdate(plugin: String, version: String, places: ProgramPlaces) -> Bool {
    let folder = (places.pluginStore(plugin) as NSString).appendingPathComponent(version)
    let claim = (folder as NSString).appendingPathComponent(afterUpdateClaim)
    for _ in 0..<2 {
      let fd = open(claim, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0o600)
      if fd >= 0 {
        let text = Data("\(getpid())\n".utf8)
        _ = text.withUnsafeBytes { write(fd, $0.baseAddress, $0.count) }
        close(fd)
        return true
      }
      guard errno == EEXIST, !claimIsLive(claim) else { return false }
      unlink(claim)
    }
    return false
  }

  static func releaseAfterUpdate(plugin: String, version: String, places: ProgramPlaces) {
    unlink(((places.pluginStore(plugin) as NSString).appendingPathComponent(version) as NSString).appendingPathComponent(afterUpdateClaim))
  }

  private static func claimIsLive(_ claim: String) -> Bool {
    var info = stat()
    guard lstat(claim, &info) == 0, (info.st_mode & S_IFMT) == S_IFREG,
      let text = try? String(contentsOfFile: claim, encoding: .utf8), let pid = pid_t(text.trimmingCharacters(in: .whitespacesAndNewlines)), pid > 0,
      let started = PluginProcessTree.entry(pid)?.started
    else { return false }
    return started / 1_000_000 <= UInt64(max(0, info.st_mtimespec.tv_sec))
  }

  static func lease(plugin: String, version: String, places: ProgramPlaces) -> String? {
    let leases = (((places.pluginStore(plugin) as NSString).appendingPathComponent(version)) as NSString).appendingPathComponent(leasesName)
    let path = (leases as NSString).appendingPathComponent("\(getpid())")
    let fd = open(path, O_WRONLY | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { return nil }
    close(fd)
    return path
  }

  static func markAfterUpdate(plugin: String, version: String, places: ProgramPlaces) {
    let marker = ((places.pluginStore(plugin) as NSString).appendingPathComponent(version) as NSString).appendingPathComponent(afterUpdateMarker)
    let fd = open(marker, O_WRONLY | O_CREAT | O_EXCL | O_CLOEXEC | O_NOFOLLOW, 0o600)
    if fd >= 0 { close(fd) }
  }

  static func binLock(_ places: ProgramPlaces) -> Int32? {
    guard realFolder(places.store, creating: true) != nil else { return nil }
    let fd = open((places.store as NSString).appendingPathComponent(".bin.lock"), O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { return nil }
    guard flock(fd, LOCK_EX) == 0 else {
      close(fd)
      return nil
    }
    return fd
  }

  @discardableResult
  static func withdrawAllBut(_ active: Set<String>, places: ProgramPlaces, keepingCopies: Set<String> = []) -> Bool {
    var clean = false
    if let binHeld = binLock(places) {
      switch openBin(places) {
      case .success(let bin):
        clean = true
        for (name, target) in linksIntoStore(places, in: bin) {
          guard let owner = owner(of: target, store: places.store), !active.contains(owner) else { continue }
          if !bin.remove(name) { clean = false }
        }
      case .failure:
        clean = !FileManager.default.fileExists(atPath: places.binDir)
      }
      close(binHeld)
    }
    let stores: [String]
    do {
      stores = try FileManager.default.contentsOfDirectory(atPath: places.store)
    } catch {
      return clean && !FileManager.default.fileExists(atPath: places.store)
    }
    for plugin in stores where isName(plugin) && !active.contains(plugin) && isRealFolder(places.pluginStore(plugin)) {
      if !withdraw(plugin: plugin, programs: [], places: places, keepCopy: keepingCopies.contains(plugin)) { clean = false }
    }
    return clean
  }

  static func lock(_ plugin: String, _ places: ProgramPlaces) -> Int32? {
    guard isName(plugin), realFolder(places.store, creating: true) != nil else { return nil }
    let fd = open((places.store as NSString).appendingPathComponent(".\(plugin).lock"), O_RDWR | O_CREAT | O_CLOEXEC | O_NOFOLLOW, 0o600)
    guard fd >= 0 else { return nil }
    guard flock(fd, LOCK_EX) == 0 else {
      close(fd)
      return nil
    }
    return fd
  }

  private static func sweepLocked(plugin: String, places: ProgramPlaces, keepCurrent: Bool) {
    let pluginStore = places.pluginStore(plugin)
    guard isRealFolder(pluginStore), let entries = try? FileManager.default.contentsOfDirectory(atPath: pluginStore) else { return }
    var keep: Set<String> = []
    if keepCurrent {
      for link in [currentName, previousName] {
        if let target = linkTarget((pluginStore as NSString).appendingPathComponent(link)) { keep.insert(target) }
      }
    }
    for entry in entries where entry != currentName && entry != previousName && !keep.contains(entry) {
      let path = (pluginStore as NSString).appendingPathComponent(entry)
      if entry.hasPrefix(".stage-") || entry.hasPrefix(".trash-") {
        if entry.hasPrefix(".trash-") || olderThan(path, seconds: 3600) { discard(path) }
        continue
      }
      guard isRealFolder(path), !isLeased(path) else { continue }
      discard(path)
    }
  }

  static func isLeased(_ versionFolder: String) -> Bool {
    let leases = (versionFolder as NSString).appendingPathComponent(leasesName)
    guard isRealFolder(leases), let names = try? FileManager.default.contentsOfDirectory(atPath: leases) else { return false }
    var live = false
    for name in names {
      let path = (leases as NSString).appendingPathComponent(name)
      guard let pid = pid_t(name), pid > 0 else { continue }
      var info = stat()
      guard lstat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFREG else { continue }
      if let started = PluginProcessTree.entry(pid)?.started, started / 1_000_000 <= UInt64(max(0, info.st_mtimespec.tv_sec)) {
        live = true
      } else {
        unlink(path)
      }
    }
    return live
  }

  static func owner(of target: String, store: String) -> String? {
    let rest = String(target.dropFirst(store.count)).split(separator: "/").first.map(String.init)
    return rest.flatMap { isName($0) ? $0 : nil }
  }

  static let downloadMismatch = "its files don't match the ones Ardia downloaded and checked"
  static let approvalMismatch = "its files changed since you approved it"

  private static func stage(
    _ folder: OpenedFolder, into pluginStore: String, target: String, approved: String, programs: [PluginProgram], expectedDigest: String, mismatch: String
  ) -> Result<String, FolderRefusal> {
    let staged = (pluginStore as NSString).appendingPathComponent(".stage-\(getpid())-\(UInt32.random(in: 0...UInt32.max))")
    guard mkdir(staged, 0o755) == 0 else { return .failure(FolderRefusal(reason: "its programs couldn't be staged", cause: FailureCause(errno: errno))) }
    let refuse = { (refusal: FolderRefusal) -> Result<String, FolderRefusal> in
      discard(staged)
      return .failure(refusal)
    }
    let destination = open(staged, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)
    guard destination >= 0 else { return refuse(FolderRefusal(reason: "its programs couldn't be staged", cause: FailureCause(errno: errno))) }
    let copied = copyTree(from: folder.fd, to: destination, relative: "", budget: PayloadBudget())
    let longest = copied == nil ? longestPath(destination) : nil
    close(destination)
    if let problem = copied { return refuse(problem) }
    guard let longest, target.utf8.count + 1 + longest < Int(MAXPATHLEN) else {
      return refuse(FolderRefusal(reason: "a path in its folder is too long for macOS once it's copied"))
    }
    if let problem = checkCopy(staged, folderId: folder.id, approved: approved, programs: nil) { return refuse(problem) }
    guard seal(staged, keepingRootWritable: true) else { return refuse(FolderRefusal(reason: "its programs couldn't be made read-only")) }
    guard payloadDigest(staged, keepingCaches: true) == expectedDigest else { return refuse(FolderRefusal(reason: mismatch, cause: .mismatch)) }
    if let problem = checkCopy(staged, folderId: folder.id, approved: approved, programs: programs) { return refuse(problem) }
    guard mkdir((staged as NSString).appendingPathComponent(leasesName), 0o700) == 0 || errno == EEXIST else {
      return refuse(FolderRefusal(reason: "its programs' lease folder couldn't be made"))
    }
    return .success(staged)
  }

  private static func checkCopy(_ staged: String, folderId: String, approved: String, programs: [PluginProgram]?) -> FolderRefusal? {
    guard let copy = PluginFiles.openFolder(staged) else { return FolderRefusal(reason: "its copy couldn't be opened") }
    defer { copy.close() }
    guard let programs else {
      guard case .text(let text) = PluginFiles.readManifest(in: copy), PluginFiles.approvalHash(text: text, folderId: folderId) == approved else {
        return FolderRefusal(reason: "its plugin.json changed since you approved it", cause: .mismatch)
      }
      return nil
    }
    for program in programs where PluginFiles.localProgram(program.path, in: copy) == nil {
      return FolderRefusal(reason: "its program \(program.path) isn't an executable file in its folder")
    }
    return nil
  }

  static func holdsApproved(_ folder: String, folderId: String, approved: String, programs: [PluginProgram] = [], expectedDigest: String) -> Bool {
    guard isRealFolder(folder), let opened = PluginFiles.openFolder(folder) else { return false }
    defer { opened.close() }
    guard case .text(let text) = PluginFiles.readManifest(in: opened), PluginFiles.approvalHash(text: text, folderId: folderId) == approved else { return false }
    guard checkTree(opened.fd) == nil, programs.allSatisfy({ PluginFiles.localProgram($0.path, in: opened) != nil }) else { return false }
    return isSealed(folder, keepingRootWritable: true) && payloadDigest(folder, keepingCaches: true) == expectedDigest
  }

  static func linkTarget(_ path: String) -> String? {
    var info = stat()
    guard lstat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFLNK else { return nil }
    return try? FileManager.default.destinationOfSymbolicLink(atPath: path)
  }

  static func swapLink(in folder: String, named name: String, to target: String) -> Bool {
    let path = (folder as NSString).appendingPathComponent(name)
    var info = stat()
    if lstat(path, &info) == 0 && (info.st_mode & S_IFMT) != S_IFLNK { return false }
    let temporary = (folder as NSString).appendingPathComponent(".\(name).\(getpid())-\(UInt32.random(in: 0...UInt32.max))")
    guard symlink(target, temporary) == 0 else { return false }
    guard rename(temporary, path) == 0 else {
      unlink(temporary)
      return false
    }
    return true
  }

  static func isInside(_ path: String, _ folder: String) -> Bool {
    let base = folder.hasSuffix("/") ? folder : folder + "/"
    return path.hasPrefix(base)
  }

  static func isRealFolder(_ path: String) -> Bool {
    var info = stat()
    return lstat(path, &info) == 0 && (info.st_mode & S_IFMT) == S_IFDIR && info.st_uid == geteuid()
  }

  static func realFolder(_ path: String, creating: Bool) -> String? {
    if creating && !isRealFolder(path) {
      try? FileManager.default.createDirectory(atPath: path, withIntermediateDirectories: true, attributes: [.posixPermissions: 0o755])
    }
    return isRealFolder(path) ? path : nil
  }

  private static func olderThan(_ path: String, seconds: Int) -> Bool {
    var info = stat()
    guard lstat(path, &info) == 0 else { return false }
    return Int(Date().timeIntervalSince1970) - info.st_mtimespec.tv_sec > seconds
  }

  static func unseal(_ root: String) {
    var info = stat()
    guard lstat(root, &info) == 0, (info.st_mode & S_IFMT) == S_IFDIR, info.st_uid == geteuid() else { return }
    chmod(root, 0o700)
    guard let walker = FileManager.default.enumerator(atPath: root) else { return }
    while let relative = walker.nextObject() as? String {
      let path = (root as NSString).appendingPathComponent(relative)
      if lstat(path, &info) == 0, (info.st_mode & S_IFMT) == S_IFDIR { chmod(path, 0o700) }
    }
  }

  static func discard(_ path: String) {
    var info = stat()
    guard lstat(path, &info) == 0 else { return }
    unseal(path)
    let parent = (path as NSString).deletingLastPathComponent
    let trash = (parent as NSString).appendingPathComponent(".trash-\(getpid())-\(UInt32.random(in: 0...UInt32.max))")
    let doomed = rename(path, trash) == 0 ? trash : path
    try? FileManager.default.removeItem(atPath: doomed)
  }
}
