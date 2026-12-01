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

  private let mirror: LoginMirror?
  private let registry: any IdentityRegistry = PhoneTestBuild.flag("ArdiaLoginsAssumeProvider") ? ProviderAssumedRegistry() : SystemIdentityRegistry()
  private var running = false
  private var again = false
  private(set) var state: State
  var listener: ((State) -> Void)?

  private init() {
    if let vault = KeychainLoginVault.fromBundle() {
      mirror = LoginMirror(vault: vault, registry: registry, note: { PendingCounts.add($0.rawValue) })
    } else {
      mirror = nil
    }
    state = State(supported: mirror != nil, providerEnabled: false, count: 0)
  }

  func refresh(_ service: SyncService) {
    guard let mirror, UIApplication.shared.isProtectedDataAvailable else { return }
    if running {
      again = true
      return
    }
    running = true
    Task { @MainActor in
      defer { running = false }
      repeat {
        again = false
        let enabled = await registry.isEnabled()
        let wanted = enabled ? service.loginsWanted : .off
        let report = await mirror.run(wanted) { record in await service.openLogin(record) }
        if PhoneTestBuild.isOn {
          let kind = switch wanted { case .off: "off"; case .unknown: "unknown"; case .on(let records): "on \(records.count)" }
          NSLog("PAGELAB logins provider=%@ wanted=%@ live=%d opened=%d openFailed=%d storeFailed=%d", enabled ? "on" : "off", kind, report.live, report.opened, report.openFailed, report.storeFailed)
        }
        publish(State(supported: true, providerEnabled: enabled, count: enabled ? report.live : 0))
      } while again
    }
  }

  func currentState() async -> State {
    guard let mirror else { return state }
    let enabled = await registry.isEnabled()
    let count = enabled ? await mirror.liveCount() : 0
    let fresh = State(supported: true, providerEnabled: enabled, count: count)
    publish(fresh)
    return fresh
  }

  func takeExtensionCounts() {
    for (field, count) in AutoFillCounts.shared?.take() ?? [:] where count > 0 {
      PendingCounts.add(field.rawValue, by: count)
    }
  }

  func openProviderSettings() async {
    guard mirror != nil else { return }
    if await registry.isEnabled() {
      try? await ASSettingsHelper.openCredentialProviderAppSettings()
      return
    }
    if await ASSettingsHelper.requestToTurnOnCredentialProviderExtension() {
      _ = await currentState()
      refresh(PhoneSyncHost.shared.service)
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

struct ProviderAssumedRegistry: IdentityRegistry {
  private let system = SystemIdentityRegistry()

  func isEnabled() async -> Bool { true }
  func replace(with identities: [LoginIdentity]) async throws { try await system.replace(with: identities) }
  func remove(_ identities: [LoginIdentity]) async throws { try await system.remove(identities) }
  func removeAll() async throws { try await system.removeAll() }
}
