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
    var leftOnPhone: Bool

    var payload: [String: Any] { ["supported": supported, "providerEnabled": providerEnabled, "count": count, "leftOnPhone": leftOnPhone] }
  }

  static var assumesProvider: Bool { PhoneTestBuild.launchArguments["ArdiaLoginsAssumeProvider"] as? Bool == true }
  static var registersIdentities: Bool { PhoneTestBuild.launchArguments["ArdiaLoginsRegisterIdentities"] as? Bool == true }

  private let publisher: LoginsPublisher?
  private let registry = SystemIdentityRegistry()
  private var driver: LoginsDriver?
  private(set) var state: State
  var listener: ((State) -> Void)?

  private init() {
    if let store = KeychainLoginStore.fromBundle(), let files = LoginFiles.shared {
      publisher = LoginsPublisher(store: store, files: files, lock: VaultLock.shared, registry: registry, registersIdentities: Self.registersIdentities, note: { PendingCounts.add($0.rawValue) })
    } else {
      publisher = nil
    }
    state = State(supported: publisher != nil, providerEnabled: false, count: 0, leftOnPhone: false)
  }

  func providerState() async -> ProviderState {
    if Self.assumesProvider { return .on }
    switch await registry.providerState() {
    case true?: return .on
    case false?:
      await publisher?.providerTurnedOff()
      return .off
    case nil: return .unknown
    }
  }

  func drive(_ service: SyncService?) {
    driver?.stop()
    driver = nil
    guard let publisher, let service else { return }
    let next = LoginsDriver(service: service, publisher: publisher, provider: { [weak self] in await self?.providerState() ?? .unknown })
    next.canRun = { UIApplication.shared.isProtectedDataAvailable }
    next.onReport = { [weak self] inputs, report in
      if PhoneTestBuild.isOn {
        let view = switch inputs.view { case .unread: "unread"; case .current(let offered): "current \(offered.entries.count)" }
        NSLog("PAGELAB logins provider=%@ connection=%@ serial=%d view=%@ decision=%@ published=%d storeFailed=%d superseded=%@ stale=%@ lockBusy=%@ leftOnPhone=%@ revokeAwaitingLock=%@", inputs.provider.rawValue, inputs.connection.id == nil ? "none" : "set", inputs.connection.serial, view, report.decision?.rawValue ?? "none", report.published, report.storeFailed, report.superseded ? "yes" : "no", report.stale ? "yes" : "no", report.lockBusy ? "yes" : "no", report.leftOnPhone ? "yes" : "no", report.revokeAwaitingLock ? "yes" : "no")
      }
      guard let self, !report.stale else { return }
      let enabled = switch inputs.provider { case .on: true; case .off: false; case .unknown: self.state.providerEnabled }
      self.publish(State(supported: true, providerEnabled: enabled, count: enabled ? report.published : 0, leftOnPhone: report.leftOnPhone))
    }
    driver = next
    next.start()
  }

  func refresh() {
    driver?.refresh()
  }

  func currentState() async -> State {
    guard let publisher else { return state }
    let left = await publisher.leftOnPhone
    let enabled: Bool
    switch await providerState() {
    case .on: enabled = true
    case .off:
      enabled = false
      refresh()
    case .unknown:
      let held = State(supported: true, providerEnabled: state.providerEnabled, count: state.count, leftOnPhone: left)
      publish(held)
      return held
    }
    let fresh = State(supported: true, providerEnabled: enabled, count: enabled ? await publisher.publishedCount() : 0, leftOnPhone: left)
    publish(fresh)
    return fresh
  }

  func removeFromPhone() async -> State {
    guard let publisher else { return state }
    _ = await publisher.revoke()
    refresh()
    return await currentState()
  }

  func takeExtensionCounts() {
    PendingCounts.takeAutoFill()
  }

  func openProviderSettings() async {
    guard publisher != nil else { return }
    if await providerState() == .on {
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

    AsyncFunction("removeFromPhone") { (promise: Promise) in
      PageViewModule.main(promise) { await PhoneLogins.shared.removeFromPhone().payload }
    }

    AsyncFunction("openProviderSettings") { (promise: Promise) in
      PageViewModule.main(promise) { () -> Bool in
        await PhoneLogins.shared.openProviderSettings()
        return true
      }
    }
  }
}
