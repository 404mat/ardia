import UIKit
import WebKit

@MainActor
public enum WebKitWarmUp {
  static let lifetime: Duration = .seconds(10)
  static let emptyDocument = "<!doctype html><meta name=viewport content=\"width=device-width\"><title></title>"

  private static var view: WKWebView?
  private static var started = false
  private static var release: Task<Void, Never>?

  static func start() {
    guard !started else { return }
    started = true
    let began = CACurrentMediaTime()
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .default()
    let view = WKWebView(frame: .zero, configuration: configuration)
    view.loadHTMLString(emptyDocument, baseURL: nil)
    self.view = view
    if PhoneTestBuild.isOn { NSLog("PAGELAB webkit warm-up made its web view in %.0f ms", (CACurrentMediaTime() - began) * 1000) }
    release = Task { @MainActor in
      try? await Task.sleep(for: lifetime)
      guard !Task.isCancelled else { return }
      end()
    }
  }

  static func end() {
    release?.cancel()
    release = nil
    view?.stopLoading()
    view = nil
  }
}
