import Foundation
import Network

public struct ResearchPage: Sendable, Equatable {
  public var url: URL
  public var html: String
}

final class ResearchPageFetcher: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
  static let maximumBytes = 2 * 1024 * 1024
  static let maximumRedirects = 10
  static let proxyStartTimeout: Duration = .seconds(3)
  static let crossOriginDropped = ["Authorization", "Cookie", "Proxy-Authorization"]

  private let proxy: ResearchProxy
  private let onRefused: @Sendable () -> Void
  private let lock = NSLock()
  private var session: URLSession?
  private var starting: Task<URLSession?, Never>?

  init(proxy: ResearchProxy, onRefused: @escaping @Sendable () -> Void) {
    self.proxy = proxy
    self.onRefused = onRefused
  }

  func stop() {
    let session = lock.withLock {
      defer { self.session = nil; self.starting = nil }
      return self.session
    }
    session?.invalidateAndCancel()
    proxy.stop()
  }

  func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest) async -> URLRequest? {
    nil
  }

  func fetch(_ url: URL, userAgent: String, languages: String, timeout: Duration, allowsHost: @Sendable (String) async -> Bool) async throws -> ResearchPage? {
    guard let session = await routedSession() else { return nil }
    let deadline = ContinuousClock.now + timeout
    var current = url
    var headers = ["User-Agent": userAgent, "Accept-Language": languages, "Accept": "text/html,application/xhtml+xml"]
    for _ in 0...Self.maximumRedirects {
      guard ResearchAddressPolicy.allows(current) else {
        onRefused()
        return nil
      }
      guard let host = current.host(percentEncoded: false), await allowsHost(host) else { return nil }
      let remaining = deadline - ContinuousClock.now
      guard remaining > .zero else { return nil }
      var request = URLRequest(url: current, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: remaining.timeInterval)
      request.httpMethod = "GET"
      request.httpShouldHandleCookies = false
      for (name, value) in headers { request.setValue(value, forHTTPHeaderField: name) }
      let (bytes, response) = try await session.bytes(for: request)
      guard let http = response as? HTTPURLResponse else { return nil }
      if [301, 302, 303, 307, 308].contains(http.statusCode), let location = http.value(forHTTPHeaderField: "Location") {
        bytes.task.cancel()
        guard let next = URL(string: location, relativeTo: current)?.absoluteURL else { return nil }
        if !Self.sameOrigin(current, next) { for name in Self.crossOriginDropped { headers[name] = nil } }
        current = next
        continue
      }
      let type = (http.value(forHTTPHeaderField: "Content-Type") ?? "").lowercased()
      guard (200...299).contains(http.statusCode), type.isEmpty || type.contains("html") else {
        bytes.task.cancel()
        return nil
      }
      var data = Data()
      data.reserveCapacity(64 * 1024)
      for try await byte in bytes {
        data.append(byte)
        if data.count >= Self.maximumBytes { break }
        if ContinuousClock.now > deadline { break }
      }
      bytes.task.cancel()
      return ResearchPage(url: http.url ?? current, html: Self.decode(data, charset: http.textEncodingName))
    }
    return nil
  }

  static func decode(_ data: Data, charset: String?) -> String {
    if let charset {
      let encoding = CFStringConvertIANACharSetNameToEncoding(charset as CFString)
      if encoding != kCFStringEncodingInvalidId, let text = String(data: data, encoding: String.Encoding(rawValue: CFStringConvertEncodingToNSStringEncoding(encoding))) {
        return text
      }
    }
    return String(decoding: data, as: UTF8.self)
  }

  static func sameOrigin(_ first: URL, _ second: URL) -> Bool {
    first.scheme?.lowercased() == second.scheme?.lowercased() && first.host()?.lowercased() == second.host()?.lowercased() && first.port == second.port
  }

  private func routedSession() async -> URLSession? {
    let task: Task<URLSession?, Never> = lock.withLock {
      if let starting { return starting }
      let proxy = proxy
      let made = Task { [weak self] () -> URLSession? in
        let endpoint = try? await proxy.start(timeout: Self.proxyStartTimeout)
        guard let endpoint, let self else {
          proxy.stop()
          return nil
        }
        let configuration = URLSessionConfiguration.ephemeral
        var route = ProxyConfiguration(httpCONNECTProxy: endpoint)
        route.allowFailover = false
        configuration.proxyConfigurations = [route]
        configuration.httpCookieAcceptPolicy = .never
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        configuration.requestCachePolicy = .reloadIgnoringLocalCacheData
        let session = URLSession(configuration: configuration, delegate: self, delegateQueue: nil)
        self.lock.withLock { self.session = session }
        return session
      }
      starting = made
      return made
    }
    return await task.value
  }
}

private extension Duration {
  var timeInterval: TimeInterval {
    let parts = components
    return TimeInterval(parts.seconds) + TimeInterval(parts.attoseconds) / 1e18
  }
}
