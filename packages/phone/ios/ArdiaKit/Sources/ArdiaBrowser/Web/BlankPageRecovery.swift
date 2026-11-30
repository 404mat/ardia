import Foundation

public enum BlankPageRecovery {
  public enum Step: Sendable {
    case none
    case rehost
    case reload
  }

  public static func next(after step: Step, drewThisDocumentBefore: Bool) -> Step {
    guard drewThisDocumentBefore else { return .none }
    switch step {
    case .none: return .rehost
    case .rehost: return .reload
    case .reload: return .none
    }
  }
}
