import ArdiaPasswords
import ArdiaSync
import AuthenticationServices
import ExpoModulesCore
import Foundation
import UIKit

@MainActor
final class PhoneLogins {
  static let shared = PhoneLogins()

  struct State: Equatable {
    var supported: Bool
    var providerEnabled: Bool
    var count: Int

    var payload: [String: Any] { ["supported": supported, "providerEnabled": providerEnabled, "count": count] }
  }

  static var assumesProvider: Bool { PhoneTestBuild.launchArguments["ArdiaLoginsAssumeProvider"] as? Bool == true }
  static var registersIdentities: Bool { PhoneTestBuild.launchArguments["ArdiaLoginsRegisterIdentities"] as? Bool == true }

  private let mirror: LoginMirror?
  private let registry = SystemIdentityRegistry()
  private var driver: LoginsDriver?
  private(set) var state: State
  var listener: ((State) -> Void)?

  private init() {
    if let vault = KeychainLoginVault.fromBundle() {
      mirror = LoginMirror(vault: vault, registry: registry, registersIdentities: Self.registersIdentities, note: { PendingCounts.add($0.rawValue) })
    } else {
      mirror = nil
    }
    state = State(supported: mirror != nil, providerEnabled: false, count: 0)
  }

  func providerState() async -> Bool? {
    Self.assumesProvider ? true : await registry.providerState()
  }

  func drive(_ service: SyncService?) {
    driver?.stop()
    driver = nil
    guard let mirror, let service else { return }
    let next = LoginsDriver(service: service, mirror: mirror, provider: { [weak self] in await self?.providerState() })
    next.canRun = { UIApplication.shared.isProtectedDataAvailable }
    next.onReport = { [weak self] provider, wanted, report in
      if PhoneTestBuild.isOn {
        let kind = switch wanted { case .off: "off"; case .unknown: "unknown"; case .on(let set): "on \(set.records.count)" }
        NSLog("PAGELAB logins provider=%@ wanted=%@ live=%d opened=%d openFailed=%d storeFailed=%d superseded=%@ revokeFailed=%@", provider.map { $0 ? "on" : "off" } ?? "unknown", kind, report.live, report.opened, report.openFailed, report.storeFailed, report.superseded ? "yes" : "no", service.loginsRevokeFailed ? "yes" : "no")
      }
      guard let provider else { return }
      self?.publish(State(supported: true, providerEnabled: provider, count: provider ? report.live : 0))
    }
    driver = next
    next.start()
  }

  func refresh() {
    driver?.refresh()
  }

  func currentState() async -> State {
    guard let mirror else { return state }
    guard let enabled = await providerState() else { return state }
    let count = enabled ? await mirror.liveCount() : 0
    let fresh = State(supported: true, providerEnabled: enabled, count: count)
    publish(fresh)
    return fresh
  }

  func takeExtensionCounts() {
    let window = UsageConsent.state()
    let counts = AutoFillCounts.shared
    counts?.setWindow(window.sharing ? window.generation : nil)
    for (field, count) in counts?.take(window: window.sharing ? window.generation : nil) ?? [:] where count > 0 {
      PendingCounts.add(field.rawValue, by: count)
    }
  }

  func openProviderSettings() async {
    guard mirror != nil else { return }
    if await providerState() == true {
      try? await ASSettingsHelper.openCredentialProviderAppSettings()
      return
    }
    if await ASSettingsHelper.requestToTurnOnCredentialProviderExtension() {
      _ = await currentState()
      refresh()
    }
  }

  private func publish(_ fresh: State) {
    guard fresh != state else { return }
    state = fresh
    listener?(fresh)
  }
}

public final class LoginsModule: Module {
  public func definition() -> ModuleDefinition {
    Name("ArdiaLogins")
    Events("onLoginsChange")

    OnStartObserving {
      onMain { [weak self] in
        PhoneLogins.shared.listener = { state in self?.sendEvent("onLoginsChange", state.payload) }
      }
    }

    OnStopObserving {
      onMain { PhoneLogins.shared.listener = nil }
    }

    AsyncFunction("state") { (promise: Promise) in
      PageViewModule.main(promise) { await PhoneLogins.shared.currentState().payload }
    }

    AsyncFunction("openProviderSettings") { (promise: Promise) in
      PageViewModule.main(promise) { () -> Bool in
        await PhoneLogins.shared.openProviderSettings()
        return true
      }
    }
  }
}
