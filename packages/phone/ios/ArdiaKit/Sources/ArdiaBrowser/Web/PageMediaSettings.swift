import Foundation

public struct PageMediaSettings: Equatable, Sendable {
  public var automaticPictureInPicture = true
  public var keepsPlaying = true
  public var skipSeconds = PageMediaCommand.standardSkip

  public init(automaticPictureInPicture: Bool = true, keepsPlaying: Bool = true, skipSeconds: Int = PageMediaCommand.standardSkip) {
    self.automaticPictureInPicture = automaticPictureInPicture
    self.keepsPlaying = keepsPlaying
    self.skipSeconds = PageMediaCommand.skipChoices.contains(skipSeconds) ? skipSeconds : PageMediaCommand.standardSkip
  }
}
