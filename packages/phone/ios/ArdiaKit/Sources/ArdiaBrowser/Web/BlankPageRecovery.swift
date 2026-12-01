import Foundation

public enum BlankPageRecovery {
  public enum Step: Sendable {
    case none
    case rehost
    case reload
  }

  public struct DrawnPlace: Equatable, Sendable {
    public let document: Int
    public let x: Int
    public let y: Int

    public init(document: Int, offset: CGPoint) {
      self.document = document
      x = Int(offset.x.rounded())
      y = Int(offset.y.rounded())
    }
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
