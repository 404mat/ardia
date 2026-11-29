import Foundation

enum UpdateFeedPolicy {
  static let loopbackHosts: Set<String> = ["127.0.0.1", "localhost", "::1"]
  static let backgroundFeed = "https://github.com/ardia-browser/ardia/releases/latest/download/appcast.xml"

  static func override(testInstance: Bool, instanceFeed: String?, defaultsFeed: String?) -> String? {
    testInstance ? instanceFeed ?? defaultsFeed : nil
  }

  static func isOff(isolated: Bool, testInstance: Bool, instanceFeed: String?) -> Bool {
    isolated && override(testInstance: testInstance, instanceFeed: instanceFeed, defaultsFeed: nil) == nil
  }

  static func feed(testInstance: Bool, background: Bool, instanceFeed: String?, defaultsFeed: String?, bundleFeed: String?) -> String? {
    let chosen = override(testInstance: testInstance, instanceFeed: instanceFeed, defaultsFeed: defaultsFeed) ?? (background ? backgroundFeed : bundleFeed)
    guard let feed = chosen?.trimmingCharacters(in: .whitespacesAndNewlines), accepts(feed, testInstance: testInstance) else { return nil }
    return feed
  }

  static func sparkleFeed(testInstance: Bool, background: Bool, instanceFeed: String?, defaultsFeed: String?, bundleFeed: String?) -> String {
    feed(testInstance: testInstance, background: background, instanceFeed: instanceFeed, defaultsFeed: defaultsFeed, bundleFeed: bundleFeed) ?? ""
  }

  static func accepts(_ feed: String, testInstance: Bool) -> Bool {
    guard let url = URL(string: feed), let scheme = url.scheme?.lowercased(), url.host?.isEmpty == false else { return false }
    if scheme == "https" { return true }
    return testInstance && scheme == "http" && loopbackHosts.contains(url.host?.lowercased() ?? "")
  }
}
