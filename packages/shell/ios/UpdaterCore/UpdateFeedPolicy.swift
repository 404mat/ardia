import Foundation

enum UpdateFeedPolicy {
  static let loopbackHosts: Set<String> = ["127.0.0.1", "localhost", "::1"]

  static func override(testInstance: Bool, instanceFeed: String?, defaultsFeed: String?) -> String? {
    testInstance ? instanceFeed ?? defaultsFeed : nil
  }

  static func accepts(_ feed: String, testInstance: Bool) -> Bool {
    guard let url = URL(string: feed), let scheme = url.scheme?.lowercased(), url.host?.isEmpty == false else { return false }
    if scheme == "https" { return true }
    return testInstance && scheme == "http" && loopbackHosts.contains(url.host?.lowercased() ?? "")
  }
}
