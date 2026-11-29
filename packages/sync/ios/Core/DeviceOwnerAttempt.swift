import Foundation
import LocalAuthentication

public final class DeviceOwnerAttempt: RecoveryGrantAttempt {
  private let reason: String
  private let hiddenAnswer: Bool?
  private let context = LAContext()

  public init(reason: String, hiddenAnswer: Bool?) {
    self.reason = reason
    self.hiddenAnswer = hiddenAnswer
  }

  public func start(_ done: @escaping (Bool) -> Void) {
    if let hiddenAnswer {
      NSLog("[sync] device owner check (%@) in a hidden test instance, no prompt: %@", reason, hiddenAnswer ? "granted" : "denied")
      return done(hiddenAnswer)
    }
    var problem: NSError?
    guard context.canEvaluatePolicy(.deviceOwnerAuthentication, error: &problem) else {
      NSLog("[sync] device owner check unavailable: %@", problem?.localizedDescription ?? "unknown")
      return done(false)
    }
    context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) { granted, _ in
      withExtendedLifetime(self) { done(granted) }
    }
  }

  public func cancel() { context.invalidate() }
}
