import ArdiaPasswords
import ArdiaSync
import AuthenticationServices
import ExpoModulesCore
import Foundation
import UIKit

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
