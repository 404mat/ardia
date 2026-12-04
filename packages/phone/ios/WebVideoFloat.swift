import AVKit
import UIKit

@MainActor
enum WebVideoFloat {
  static var isPresentingWebVideo: Bool {
    UIApplication.shared.connectedScenes
      .compactMap { $0 as? UIWindowScene }
      .flatMap(\.windows)
      .contains { window in
        !window.isHidden && window.rootViewController?.children.contains { $0 is AVPlayerViewController } == true
      }
  }
}
