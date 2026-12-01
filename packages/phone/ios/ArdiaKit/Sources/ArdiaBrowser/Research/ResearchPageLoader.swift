import Foundation
import Network
import Synchronization
import WebKit

@MainActor
public final class ResearchPageLoader {
  static let searchTimeout: Duration = .seconds(10)
  static let pageTimeout: Duration = .seconds(8)
  static let settle: Duration = .milliseconds(350)

  static let userAgent = "Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) " + BrowserUserAgent.applicationName

  static let pageGuard = """
    (() => {
    for (const name of ["WebSocket", "WebTransport", "RTCPeerConnection", "webkitRTCPeerConnection"]) {
    try { Object.defineProperty(window, name, { value: undefined, writable: false, configurable: false }); } catch (_) {}
    }
    try { Object.defineProperty(Navigator.prototype, "serviceWorker", { get: () => undefined, configurable: false }); } catch (_) {}
    })();
    """

  private let dataStore = WKWebsiteDataStore.nonPersistent()
  private let blocker: ContentBlocker?
  private let blockedResources = BlockedResourceCounter()
  private let proxy: ResearchProxy
  private let refusals: Refusals
  private var proxyReady: Task<Bool, Never>?

  public var refusedPrivateAddress: Bool { refusals.happened }

  public convenience init(blocker: ContentBlocker?) {
    let refusals = Refusals()
    self.init(blocker: blocker, refusals: refusals, proxy: ResearchProxy(onRefused: { refusals.record() }))
  }

  convenience init(blocker: ContentBlocker?, resolve: @escaping ResearchProxy.Resolve, route: @escaping ResearchProxy.Route) {
    let refusals = Refusals()
    self.init(blocker: blocker, refusals: refusals, proxy: ResearchProxy(resolve: resolve, route: route, onRefused: { refusals.record() }))
  }

  private init(blocker: ContentBlocker?, refusals: Refusals, proxy: ResearchProxy) {
    self.blocker = blocker
    self.refusals = refusals
    self.proxy = proxy
  }

  deinit {
    proxy.stop()
  }

  public func searchLinks(for query: String) async throws -> [ResearchLink] {
    guard let page = ResearchSearch.resultsPage(for: query) else { return [] }
    var request = URLRequest(url: page, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: Self.searchTimeout.seconds)
    request.setValue(Self.userAgent, forHTTPHeaderField: "User-Agent")
    request.setValue(Locale.preferredLanguages.prefix(3).joined(separator: ","), forHTTPHeaderField: "Accept-Language")
    let (data, response) = try await URLSession(configuration: .ephemeral).data(for: request)
    guard (response as? HTTPURLResponse)?.statusCode == 200 else { return [] }
    return ResearchSearch.links(fromHTML: String(decoding: data, as: UTF8.self))
  }

  public func read(_ link: ResearchLink) async -> ReadableContent? {
    guard ResearchAddressPolicy.allows(link.url) else {
      refusals.record()
      return nil
    }
    guard await startProxy() else { return nil }
    let webView = makeWebView()
    defer { webView.stopLoading() }
    do {
      let waiter = try await load(link.url, in: webView, timeout: Self.pageTimeout)
      try await Task.sleep(for: Self.settle)
      guard !waiter.refused else { return nil }
      return try await ReadableContent.extract(from: webView)
    } catch {
      return nil
    }
  }

  private func startProxy() async -> Bool {
    if let proxyReady { return await proxyReady.value }
    let proxy = proxy
    let dataStore = dataStore
    let task = Task { @MainActor in
      guard let endpoint = try? await proxy.start() else { return false }
      var configuration = ProxyConfiguration(httpCONNECTProxy: endpoint)
      configuration.allowFailover = false
      dataStore.proxyConfigurations = [configuration]
      return true
    }
    proxyReady = task
    return await task.value
  }

  private func makeWebView() -> WKWebView {
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = dataStore
    configuration.applicationNameForUserAgent = BrowserUserAgent.applicationName
    configuration.mediaTypesRequiringUserActionForPlayback = .all
    #if os(iOS)
      configuration.allowsInlineMediaPlayback = false
    #endif
    configuration.defaultWebpagePreferences.preferredContentMode = .mobile
    configuration.userContentController.addUserScript(WKUserScript(source: Self.pageGuard, injectionTime: .atDocumentStart, forMainFrameOnly: false))
    blocker?.install(on: configuration.userContentController, counter: blockedResources)
    return WKWebView(frame: CGRect(x: 0, y: 0, width: 390, height: 844), configuration: configuration)
  }

  private func load(_ url: URL, in webView: WKWebView, timeout: Duration) async throws -> PageLoadWaiter {
    let waiter = PageLoadWaiter(refusals: refusals)
    webView.navigationDelegate = waiter
    try await withTaskCancellationHandler {
      try await withCheckedThrowingContinuation { (continuation: CheckedContinuation<Void, Error>) in
        waiter.continuation = continuation
        blocker?.prepareNavigation(of: webView.configuration.userContentController, toHost: url.host(), isPrivate: true)
        webView.load(URLRequest(url: url, timeoutInterval: timeout.seconds))
        Task { @MainActor [weak waiter] in
          try? await Task.sleep(for: timeout)
          waiter?.finish(nil)
        }
      }
    } onCancel: {
      Task { @MainActor in waiter.finish(CancellationError()) }
    }
    webView.navigationDelegate = nil
    return waiter
  }
}

final class Refusals: Sendable {
  private let count = Atomic<Int>(0)

  var happened: Bool { count.load(ordering: .relaxed) > 0 }

  func record() {
    count.add(1, ordering: .relaxed)
  }
}

@MainActor
private final class PageLoadWaiter: NSObject, WKNavigationDelegate {
  var continuation: CheckedContinuation<Void, Error>?
  private(set) var refused = false
  private let refusals: Refusals

  init(refusals: Refusals) {
    self.refusals = refusals
  }

  func finish(_ error: Error?) {
    guard let continuation else { return }
    self.continuation = nil
    if let error { continuation.resume(throwing: error) } else { continuation.resume() }
  }

  func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
    finish(nil)
  }

  func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
    failUnlessReplaced(error)
  }

  func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
    failUnlessReplaced(error)
  }

  func webView(_ webView: WKWebView, didReceiveServerRedirectForProvisionalNavigation navigation: WKNavigation!) {
    guard let url = webView.url, !ResearchAddressPolicy.allows(url) else { return }
    refuse(webView)
  }

  private func failUnlessReplaced(_ error: Error) {
    let error = error as NSError
    let replaced = (error.domain == NSURLErrorDomain && error.code == NSURLErrorCancelled) || (error.domain == WKError.errorDomain && error.code == 102)
    if !replaced || refused { finish(error) }
  }

  private func refuse(_ webView: WKWebView) {
    refused = true
    refusals.record()
    webView.stopLoading()
    finish(CancellationError())
  }

  func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
    guard let url = navigationAction.request.url, let scheme = url.scheme?.lowercased() else { return .cancel }
    if scheme == "about" { return .allow }
    guard scheme == "https" || scheme == "http" else { return .cancel }
    guard ResearchAddressPolicy.allows(url) else {
      if navigationAction.targetFrame?.isMainFrame ?? true {
        refused = true
        finish(CancellationError())
      }
      refusals.record()
      return .cancel
    }
    return .allow
  }
}

private extension Duration {
  var seconds: TimeInterval {
    let parts = components
    return TimeInterval(parts.seconds) + TimeInterval(parts.attoseconds) / 1e18
  }
}
