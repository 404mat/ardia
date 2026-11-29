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
  static let statusStopped = Int(SIGKILL)
  private static var started = Set<String>()
  private static var runningVersion: String?
  private static var attempt: Attempt?
  private static var generation = 0
  private static var afterRun: [() -> Void] = []
  private static var watchingQuit = false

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
    guard runningVersion == version else { return install() }
    var waiting = true
    let proceed = {
      guard waiting else { return }
      waiting = false
      install()
    }
    afterRun.append(proceed)
    DispatchQueue.main.asyncAfter(deadline: .now() + installHold, execute: proceed)
  }

  static func stop() {
    attempt?.stop()
    attempt = nil
    runningVersion = nil
    generation += 1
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

    init(version: String) {
      self.version = version
      UpdatePrewarm.save(version: version, status: UpdatePrewarm.statusStarted, ms: 0)
    }

    var isRunning: Bool {
      lock.lock()
      defer { lock.unlock() }
      return !settled && pid != 0
    }

    func spawn(_ start: () throws -> pid_t) throws -> pid_t? {
      lock.lock()
      defer { lock.unlock() }
      guard !settled else { return nil }
      pid = try start()
      return pid
    }

    func stop() {
      lock.lock()
      defer { lock.unlock() }
      if !settled, pid != 0 { kill(pid, SIGKILL) }
      settle(status: UpdatePrewarm.statusStopped)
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
    UserDefaults.standard.set(["build": version, "at": Date().timeIntervalSince1970 * 1000, "ms": ms, "status": status], forKey: lastRunKey)
  }

  private static func launch(_ bundle: URL, version: String) {
    if !watchingQuit {
      watchingQuit = true
      NotificationCenter.default.addObserver(forName: NSApplication.willTerminateNotification, object: nil, queue: .main) { _ in stop() }
    }
    generation += 1
    let current = generation
    let tried = Attempt(version: version)
    attempt = tried
    runningVersion = version
    var env = LaunchConfig.shared.environmentForChildProcesses.filter { !$0.key.hasPrefix("DYLD_") }
    env["ARDIA_PREWARM"] = "1"
    DispatchQueue.global(qos: .utility).async {
      let failed = { (status: Int, why: String) in
        tried.record(status: status)
        NSLog("Ardia: not prewarming update \(version): \(why)")
        DispatchQueue.main.async { finish(current) }
      }
      let copy: PrivateBundleCopy
      do {
        copy = try PrivateBundleCopy.make(of: bundle)
      } catch {
        return failed(statusCopyFailed, "couldn't copy \(bundle.path) somewhere private (\(error))")
      }
      guard let requirement = ownRequirement, copy.satisfies(requirement) else {
        copy.remove()
        return failed(statusRejected, "its signature isn't this app's")
      }
      let pid: pid_t
      do {
        guard let started = try tried.spawn({ try DisclaimedSpawn.spawn(copy.executable, environment: env) }) else { return copy.remove() }
        pid = started
      } catch let refused as DisclaimedSpawn.Failure where refused.isDisclaim {
        copy.remove()
        return failed(statusUndisclaimed, "couldn't launch it as its own responsible process (\(refused))")
      } catch {
        copy.remove()
        return failed(statusSpawnFailed, "couldn't launch it (\(error))")
      }
      let waiter = Thread {
        tried.record(status: DisclaimedSpawn.waitForExit(pid) ?? statusSpawnFailed)
        DisclaimedSpawn.reap(pid)
        DispatchQueue.main.async { finish(current) }
        StagedUpdateCopies.unregister(copy.bundle)
        copy.remove()
      }
      waiter.name = "Ardia update prewarm"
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
