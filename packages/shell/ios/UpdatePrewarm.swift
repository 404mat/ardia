import AppKit
import ArdiaCore
import Sparkle

enum UpdatePrewarm {
  static let timeout: TimeInterval = 90
  static let installHold: TimeInterval = 15
  static let lastRunKey = "ACUpdatePrewarm"
  static let statusStarted = -1
  static let statusSpawnFailed = -2
  static let statusRejected = -3
  static let statusUndisclaimed = -4
  static let statusCopyFailed = -5
  static let statusStopped = -6
  static let statusSignaled = -7
  static let statusWrongVersion = -8
  static let quitUnregisterDeadline: TimeInterval = 2
  static let quitCleanupDeadline: TimeInterval = StagedUpdateCopies.unregisterDeadline + 3
  static let installCleanupDeadline: TimeInterval = 5
  static let recordVersion = 2
  private static var started = Set<String>()
  private static var runningVersion: String?
  private static var attempt: Attempt?
  private static var generation = 0
  private static var afterRun: [() -> Void] = []
  private static var watchingQuit = false
  private static let cleaning = DispatchGroup()

  static func start(version: String) {
    guard !started.contains(version) else { return }
    started.insert(version)
    warm(version: version)
  }

  static func warm(version: String) {
    guard runningVersion != version, LaunchConfig.shared.switchOn("updatePrewarm"),
      let staged = stagedApp(version: version)
    else { return }
    stop()
    launch(staged.bundleURL, version: version)
  }

  static func beforeInstall(version: String, install: @escaping () -> Void) {
    warm(version: version)
    var waiting = true
    let proceed = {
      guard waiting else { return }
      waiting = false
      afterCleanup(install)
    }
    guard runningVersion == version else { return proceed() }
    afterRun.append(proceed)
    DispatchQueue.main.asyncAfter(deadline: .now() + installHold) {
      guard waiting else { return }
      if runningVersion == version {
        NSLog("Ardia: update prewarm still running after \(Int(installHold)) s; stopping it before installing")
        stop()
      }
      proceed()
    }
  }

  static func afterCleanup(deadline: TimeInterval = installCleanupDeadline, _ next: @escaping () -> Void) {
    var done = false
    let once = { (late: Bool) in
      guard !done else { return }
      done = true
      if late { NSLog("Ardia: update prewarm cleanup still running after \(Int(deadline)) s; installing anyway") }
      next()
    }
    cleaning.notify(queue: .main) { once(false) }
    DispatchQueue.main.asyncAfter(deadline: .now() + deadline) { once(true) }
  }

  static func stop() {
    attempt?.stop()
    attempt = nil
    runningVersion = nil
    generation += 1
  }

  static func stopForQuit() {
    let stopping = attempt
    stop()
    if let copy = stopping?.takeCopy() { discard(copy, unregisterDeadline: quitUnregisterDeadline) }
    guard cleaning.wait(timeout: .now() + quitCleanupDeadline) == .timedOut else { return }
    NSLog("Ardia: update prewarm cleanup still running after \(Int(quitCleanupDeadline)) s; quitting anyway")
  }

  static func sweepAbandonedCopies() {
    DispatchQueue.global(qos: .utility).async {
      for folder in PrivateBundleCopy.abandonedFolders() {
        let apps = (try? FileManager.default.contentsOfDirectory(at: folder, includingPropertiesForKeys: nil)) ?? []
        for app in apps where app.pathExtension == "app" { StagedUpdateCopies.unregister(app) }
        PrivateBundleCopy.remove(folder)
        NSLog("Ardia: removed an abandoned update prewarm copy at \(folder.path)")
      }
    }
  }

  static func status(of ending: DisclaimedSpawn.Ending?) -> Int {
    switch ending {
    case .exited(let code): return Int(code)
    case .signaled: return statusSignaled
    case nil: return statusSpawnFailed
    }
  }

  private static func discard(_ copy: PrivateBundleCopy, unregisterDeadline: TimeInterval = StagedUpdateCopies.unregisterDeadline) {
    StagedUpdateCopies.unregister(copy.bundle, deadline: unregisterDeadline)
    copy.remove()
  }

  static func signedLikeThisApp(_ bundle: URL) -> Bool {
    guard let requirement = ownRequirement else { return false }
    var code: SecStaticCode?
    guard SecStaticCodeCreateWithPath(bundle as CFURL, [], &code) == errSecSuccess, let code else { return false }
    return SecStaticCodeCheckValidity(code, PrivateBundleCopy.verifyFlags, requirement) == errSecSuccess
  }

  private static let ownRequirement: SecRequirement? = {
    var running: SecCode?
    var code: SecStaticCode?
    var requirement: SecRequirement?
    guard SecCodeCopySelf([], &running) == errSecSuccess, let running,
      SecCodeCopyStaticCode(running, [], &code) == errSecSuccess, let code,
      SecCodeCopyDesignatedRequirement(code, [], &requirement) == errSecSuccess
    else { return nil }
    return requirement
  }()

  private final class Attempt {
    let version: String
    private let began = Date()
    private let lock = NSLock()
    private var settled = false
    private var pid: pid_t = 0
    private var suspended: pid_t = 0
    private var copy: PrivateBundleCopy?

    init(version: String) {
      self.version = version
      UpdatePrewarm.save(version: version, status: UpdatePrewarm.statusStarted, ms: 0)
    }

    var isRunning: Bool {
      lock.lock()
      defer { lock.unlock() }
      return !settled && pid != 0
    }

    var isSettled: Bool {
      lock.lock()
      defer { lock.unlock() }
      return settled
    }

    func adopt(_ made: PrivateBundleCopy) -> Bool {
      lock.lock()
      defer { lock.unlock() }
      guard !settled else { return false }
      copy = made
      return true
    }

    func takeCopy() -> PrivateBundleCopy? {
      lock.lock()
      defer { lock.unlock() }
      let taken = copy
      copy = nil
      return taken
    }

    func admit(_ child: pid_t, verify: (pid_t) -> Bool) -> Bool {
      guard hold(child) else { return false }
      let verified = verify(child)
      return letGo(child) && verified
    }

    func started(_ child: pid_t) -> Bool {
      lock.lock()
      defer { lock.unlock() }
      guard !settled else {
        kill(child, SIGKILL)
        return false
      }
      pid = child
      return true
    }

    func stop() {
      lock.lock()
      defer { lock.unlock() }
      if !settled {
        if pid != 0 { kill(pid, SIGKILL) }
        if suspended != 0 { kill(suspended, SIGKILL) }
      }
      settle(status: UpdatePrewarm.statusStopped)
    }

    private func hold(_ child: pid_t) -> Bool {
      lock.lock()
      defer { lock.unlock() }
      guard !settled else { return false }
      suspended = child
      return true
    }

    private func letGo(_ child: pid_t) -> Bool {
      lock.lock()
      defer { lock.unlock() }
      if suspended == child { suspended = 0 }
      return !settled
    }

    func record(status: Int) {
      lock.lock()
      defer { lock.unlock() }
      settle(status: status)
    }

    private func settle(status: Int) {
      guard !settled else { return }
      settled = true
      pid = 0
      let ms = Int(Date().timeIntervalSince(began) * 1000)
      UpdatePrewarm.save(version: version, status: status, ms: ms)
      NSLog("Ardia: prewarmed update \(version) in \(ms) ms (status \(status))")
    }
  }

  private static func save(version: String, status: Int, ms: Int) {
    UserDefaults.standard.set(["build": version, "at": Date().timeIntervalSince1970 * 1000, "ms": ms, "status": status, "v": recordVersion], forKey: lastRunKey)
  }

  private static func launch(_ bundle: URL, version: String) {
    if !watchingQuit {
      watchingQuit = true
      NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { _ in stopForQuit() }
    }
    generation += 1
    let current = generation
    let tried = Attempt(version: version)
    attempt = tried
    runningVersion = version
    var env = LaunchConfig.shared.environmentForChildProcesses.filter { !$0.key.hasPrefix("DYLD_") }
    env["ARDIA_PREWARM"] = "1"
    cleaning.enter()
    DispatchQueue.global(qos: .utility).async {
      var waiterLeaves = false
      defer { if !waiterLeaves { cleaning.leave() } }
      let failed = { (status: Int, why: String) in
        tried.record(status: status)
        NSLog("Ardia: not prewarming update \(version): \(why)")
        DispatchQueue.main.async { finish(current) }
      }
      let made: PrivateBundleCopy
      do {
        guard let root = StagedUpdateCopies.installationRoot() else { throw PrivateBundleCopy.Failure.staging(ENOENT) }
        made = try PrivateBundleCopy.make(of: bundle, under: root)
      } catch {
        return failed(statusCopyFailed, "couldn't copy \(bundle.path) somewhere private (\(error))")
      }
      guard tried.adopt(made) else { return made.remove() }
      let release = {
        if let copy = tried.takeCopy() { discard(copy) }
      }
      guard let requirement = ownRequirement, let verified = made.verifiedCdhashes(requirement) else {
        release()
        return failed(statusRejected, "its signature isn't this app's")
      }
      guard made.version == version else {
        release()
        return failed(statusWrongVersion, "its private copy is build \(made.version ?? "unknown"), not \(version)")
      }
      guard !tried.isSettled else { return release() }
      let pid: pid_t
      do {
        pid = try DisclaimedSpawn.spawn(made.executable, environment: env, admit: { child in
          tried.admit(child) { made.admits($0, requirement, expecting: verified) }
        })
      } catch where tried.isSettled {
        return release()
      } catch let refused as DisclaimedSpawn.Failure where refused.isDisclaim {
        release()
        return failed(statusUndisclaimed, "couldn't launch it as its own responsible process (\(refused))")
      } catch DisclaimedSpawn.Failure.rejected {
        release()
        return failed(statusRejected, "the launched copy isn't signed like this app")
      } catch {
        release()
        return failed(statusSpawnFailed, "couldn't launch it (\(error))")
      }
      guard tried.started(pid) else {
        DisclaimedSpawn.reap(pid)
        return release()
      }
      let waiter = Thread {
        tried.record(status: status(of: DisclaimedSpawn.waitForExit(pid)))
        DisclaimedSpawn.reap(pid)
        release()
        cleaning.leave()
        DispatchQueue.main.async { finish(current) }
      }
      waiter.name = "Ardia update prewarm"
      waiterLeaves = true
      waiter.start()
      DispatchQueue.main.asyncAfter(deadline: .now() + timeout) {
        guard attempt === tried, tried.isRunning else { return }
        NSLog("Ardia: update prewarm still running after \(Int(timeout)) s; stopping it")
        stop()
      }
    }
  }

  private static func finish(_ which: Int) {
    guard which == generation else { return }
    runningVersion = nil
    attempt = nil
    let waiting = afterRun
    afterRun = []
    waiting.forEach { $0() }
  }

  static func stagedApp(version: String, bundleId: String? = Bundle.main.bundleIdentifier, caches: URL? = StagedUpdateCopies.userCaches) -> Bundle? {
    stagedApps(bundleId: bundleId, caches: caches)
      .filter { $0.bundle.infoDictionary?["CFBundleVersion"] as? String == version }
      .max { $0.modified < $1.modified }?.bundle
  }

  static func stagedApps(bundleId: String? = Bundle.main.bundleIdentifier, caches: URL? = StagedUpdateCopies.userCaches) -> [(bundle: Bundle, modified: Date)] {
    StagedUpdateCopies.copies(bundleId: bundleId, caches: caches).filter { staged in
      staged.bundle.executableURL.map { FileManager.default.isExecutableFile(atPath: $0.path) } ?? false
    }
  }
}
