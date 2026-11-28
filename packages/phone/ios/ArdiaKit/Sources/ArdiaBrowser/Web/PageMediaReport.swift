import Foundation

public struct PageMediaReport: Equatable, Sendable {
  public enum State: String, Sendable {
    case playing
    case paused
    case none
  }

  public var token: String
  public var state: State
  public var hasVideo: Bool
  public var title: String
  public var artist: String
  public var artworkURL: String?
  public var duration: Double?
  public var position: Double
  public var rate: Double
  public var canPrevious: Bool
  public var canNext: Bool
  public var canPictureInPicture: Bool
  public var inPictureInPicture: Bool
  public var isFullscreen: Bool
  public var plays: Int
  public var keepsPlaying: Bool?

  public static let longestText = 200
  public static let longestArtworkURL = 2048
  public static let longestDuration: Double = 7 * 24 * 3600
  public static let fastestRate: Double = 16
  public static let mostPlays = 1_000_000

  public init(token: String, state: State, hasVideo: Bool = false, title: String = "", artist: String = "", artworkURL: String? = nil, duration: Double? = nil, position: Double = 0, rate: Double = 1, canPrevious: Bool = false, canNext: Bool = false, canPictureInPicture: Bool = false, inPictureInPicture: Bool = false, isFullscreen: Bool = false, plays: Int = 0, keepsPlaying: Bool? = nil) {
    self.token = token
    self.state = state
    self.hasVideo = hasVideo
    self.title = title
    self.artist = artist
    self.artworkURL = artworkURL
    self.duration = duration
    self.position = position
    self.rate = rate
    self.canPrevious = canPrevious
    self.canNext = canNext
    self.canPictureInPicture = canPictureInPicture
    self.inPictureInPicture = inPictureInPicture
    self.isFullscreen = isFullscreen
    self.plays = plays
    self.keepsPlaying = keepsPlaying
  }

  public static func parse(_ body: Any?) -> PageMediaReport? {
    guard let fields = body as? [String: Any], fields["type"] as? String == "media",
          let token = PageMediaMessage.token(fields["token"]),
          let state = (fields["state"] as? String).flatMap(State.init(rawValue:)) else { return nil }
    let duration = finite(fields["duration"]).flatMap { $0 > 0 && $0 <= longestDuration ? $0 : nil }
    let position = min(max(finite(fields["position"]) ?? 0, 0), duration ?? longestDuration)
    return PageMediaReport(
      token: token,
      state: state,
      hasVideo: flag(fields["hasVideo"]),
      title: cleanText(fields["title"]),
      artist: cleanText(fields["artist"]),
      artworkURL: artwork(fields["artwork"]),
      duration: duration,
      position: position,
      rate: min(max(finite(fields["rate"]) ?? 1, 0), fastestRate),
      canPrevious: flag(fields["canPrevious"]),
      canNext: flag(fields["canNext"]),
      canPictureInPicture: flag(fields["canPictureInPicture"]),
      inPictureInPicture: flag(fields["inPictureInPicture"]),
      isFullscreen: flag(fields["isFullscreen"]),
      plays: Int(min(max(finite(fields["plays"]) ?? 0, 0), Double(mostPlays))),
      keepsPlaying: setting(fields["keepsPlaying"])
    )
  }

  public static func cleanText(_ value: Any?) -> String {
    guard let text = value as? String else { return "" }
    var kept = String.UnicodeScalarView()
    var lastWasSpace = true
    for scalar in text.unicodeScalars.prefix(longestText * 4) {
      let category = scalar.properties.generalCategory
      let joins = scalar.value == 0x200D && !lastWasSpace
      let isSpace = !joins && (scalar.properties.isWhitespace || category == .control || category == .format || category == .lineSeparator || category == .paragraphSeparator || category == .surrogate || category == .privateUse || category == .unassigned)
      if isSpace {
        if !lastWasSpace { kept.append(" ") }
        lastWasSpace = true
      } else {
        kept.append(scalar)
        lastWasSpace = false
      }
    }
    let trimmed = String(kept).trimmingCharacters(in: .whitespaces)
    return trimmed.count > longestText ? String(trimmed.prefix(longestText)) : trimmed
  }

  static func artwork(_ value: Any?) -> String? {
    guard let text = value as? String, !text.isEmpty, text.utf8.count <= longestArtworkURL,
          !text.unicodeScalars.contains(where: { $0.properties.isWhitespace || $0.properties.generalCategory == .control || $0.properties.generalCategory == .format || $0.value > 0x7E }),
          let components = URLComponents(string: text), components.scheme?.lowercased() == "https",
          let host = components.host, !host.isEmpty, components.user == nil, components.password == nil,
          let url = components.url else { return nil }
    return url.absoluteString
  }

  static func finite(_ value: Any?) -> Double? {
    guard let number = value as? NSNumber, CFGetTypeID(number) != CFBooleanGetTypeID() else { return nil }
    let double = number.doubleValue
    return double.isFinite ? double : nil
  }

  static func setting(_ value: Any?) -> Bool? {
    guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return nil }
    return number.boolValue
  }

  static func flag(_ value: Any?) -> Bool {
    guard let number = value as? NSNumber, CFGetTypeID(number) == CFBooleanGetTypeID() else { return false }
    return number.boolValue
  }
}
