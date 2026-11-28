import Foundation

public enum PageMediaMessage: Sendable, Equatable {
  case report(PageMediaReport)
  case left(token: String, outcome: PageMediaLeaveOutcome)
  case hello(token: String, keepsPlaying: Bool?)
  case gone(token: String)
  case undone(token: String, generation: Int, resumed: Int, refused: Int)

  public static func parse(_ body: Any?) -> PageMediaMessage? {
    if let report = PageMediaReport.parse(body) { return .report(report) }
    if let fields = body as? [String: Any], let kind = fields["type"] as? String, kind == "hello" || kind == "gone", let token = token(fields["token"]) {
      return kind == "hello" ? .hello(token: token, keepsPlaying: PageMediaReport.setting(fields["keepsPlaying"])) : .gone(token: token)
    }
    if let fields = body as? [String: Any], fields["type"] as? String == "undone", let token = token(fields["token"]) {
      let generation = PageMediaDeparture.pausedCount(fields["generation"], most: Int(Int32.max))
      let resumed = PageMediaDeparture.pausedCount(fields["resumed"])
      let refused = PageMediaDeparture.pausedCount(fields["refused"])
      guard generation > 0, resumed + refused > 0 else { return nil }
      return .undone(token: token, generation: generation, resumed: resumed, refused: refused)
    }
    guard let fields = body as? [String: Any], fields["type"] as? String == "left", let token = token(fields["token"]),
          let outcome = (fields["outcome"] as? String).flatMap(PageMediaLeaveOutcome.init(rawValue:)) else { return nil }
    return .left(token: token, outcome: outcome)
  }

  static func token(_ value: Any?) -> String? {
    guard let text = value as? String, (6...16).contains(text.utf8.count), text.utf8.allSatisfy({ (0x30...0x39).contains($0) || (0x61...0x7A).contains($0) }) else { return nil }
    return text
  }
}
