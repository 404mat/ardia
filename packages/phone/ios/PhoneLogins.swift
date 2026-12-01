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

  private let publisher: LoginsPublisher?
  private let lookup = ProviderLookup { await ASCredentialIdentityStore.shared.state().isEnabled }
  private var driver: LoginsDriver?
  private(set) var state: State
  var listener: ((State) -> Void)?

  private init() {
    if let store = KeychainLoginStore.fromBundle(), let files = LoginFiles.shared, let lock = VaultLock.shared {
      publisher = LoginsPublisher(store: store, files: files, lock: lock, note: { PendingCounts.add($0.rawValue) })
    } else {
      publisher = nil
    }
    state = State(supported: publisher != nil, providerEnabled: false, count: 0, leftOnPhone: false)
    Task { [publisher] in
      await publisher?.onRevokeSettled {
        Task { @MainActor in await PhoneLogins.shared.revokeSettled() }
      }
    }
  }

  private func revokeSettled() async {
    refresh()
    _ = await currentState()
  }

  func providerState(epoch: Int) async -> ProviderState {
    if Self.assumesProvider { return .on }
    let state = await lookup.state(epoch: epoch)
    if state == .off, let publisher { _ = await publisher.providerTurnedOff() }
    return state
  }

  func drive(_ service: SyncService?) {
    driver?.stop()
    driver = nil
    guard let publisher else { return }
    guard let service else {
      Task { _ = await publisher.revoke() }
      return
    }
    let next = LoginsDriver(service: service, publisher: publisher, provider: { [weak self] epoch in await self?.providerState(epoch: epoch) ?? .unknown })
    next.canRun = { UIApplication.shared.isProtectedDataAvailable }
    next.onReport = { [weak self] inputs, report in
      if PhoneTestBuild.isOn {
        let view = switch inputs.view { case .unread: "unread"; case .current(let offered): "current \(offered.entries.count)" }
        NSLog("PAGELAB logins provider=%@ connection=%@ serial=%d view=%@ decision=%@ revoke=%@ published=%d storeFailed=%d superseded=%@ stale=%@ lockBusy=%@ leftOnPhone=%@", inputs.provider.rawValue, inputs.connection.id == nil ? "none" : "set", inputs.connection.serial, view, report.decision?.rawValue ?? "none", report.revoke?.rawValue ?? "none", report.published, report.storeFailed, report.superseded ? "yes" : "no", report.stale ? "yes" : "no", report.lockBusy ? "yes" : "no", report.leftOnPhone ? "yes" : "no")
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
    let status = await LoginsStatus.sample(publisher) { epoch in await self.providerState(epoch: epoch) }
    let enabled: Bool
    switch status.provider {
    case .on: enabled = true
    case .off:
      enabled = false
      refresh()
    case .unknown:
      let held = State(supported: true, providerEnabled: state.providerEnabled, count: state.count, leftOnPhone: status.leftOnPhone)
      publish(held)
      return held
    }
    let fresh = State(supported: true, providerEnabled: enabled, count: status.count, leftOnPhone: status.leftOnPhone)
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
    guard let publisher else { return }
    if await providerState(epoch: publisher.currentEpoch) == .on {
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
