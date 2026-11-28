import Foundation

public enum PageMediaCommand: String, CaseIterable, Sendable {
  case play
  case pause
  case skip
  case previous
  case next
  case pictureInPicture
  case leavePictureInPicture
  case leave
  case returned
  case keepPlaying
  case depart

  public static let skipChoices: [Int] = [10, 15, 30]
  public static let standardSkip = 15

  public static func skipSeconds(_ value: Double?) -> Int? {
    guard let value, let choice = skipChoices.first(where: { Double($0) == value.magnitude }) else { return nil }
    return value < 0 ? -choice : choice
  }

  public func script(token: String, seconds: Int?, stamp: Int = 0, until: Int = 0) -> String? {
    guard PageMediaMessage.token(token) != nil else { return nil }
    if self == .skip, seconds == nil { return nil }
    let argument = self == .skip || self == .keepPlaying || self == .depart ? String(seconds ?? 0) : "0"
    let extra = self == .depart ? ", \(max(stamp, 0)), \(max(until, 0))" : self == .returned ? ", \(max(stamp, 0))" : ""
    let call = "window.\(PageMediaScript.commandName)(\"\(token)\", \"\(rawValue)\", \(argument)\(extra))"
    if self == .depart { return "typeof window.\(PageMediaScript.commandName) === \"function\" ? (Number(\(call)) || 0) : 0" }
    return "typeof window.\(PageMediaScript.commandName) === \"function\" && \(call) === true"
  }
}
