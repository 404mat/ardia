import XCTest
@testable import ArdiaUpdaterCore

final class UpdateFeedPolicyTests: XCTestCase {
  private let bundleFeed = "https://ardia.dev/appcast.xml"
  private let planted = "http://evil.example/appcast.xml"

  private func sparkle296FeedLookup(delegate: String?, userDefaults: UserDefaults, infoPlist: String?) -> URL? {
    guard let found = delegate ?? userDefaults.string(forKey: "SUFeedURL") ?? infoPlist else { return nil }
    let trimmed = found.trimmingCharacters(in: CharacterSet(charactersIn: "\"'"))
    return trimmed.isEmpty ? nil : URL(string: trimmed)
  }

  private func scratchDefaults() -> UserDefaults {
    let name = "UpdateFeedPolicyTests.\(UUID().uuidString)"
    let defaults = UserDefaults(suiteName: name)!
    addTeardownBlock { defaults.removePersistentDomain(forName: name) }
    return defaults
  }

  func testADistributionBuildIgnoresEveryOverride() {
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: false, instanceFeed: "https://evil.example/appcast.xml", defaultsFeed: nil))
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: false, instanceFeed: nil, defaultsFeed: "https://evil.example/appcast.xml"))
    XCTAssertEqual(
      UpdateFeedPolicy.feed(testInstance: false, background: false, instanceFeed: "https://evil.example/a.xml", defaultsFeed: "https://evil.example/b.xml", bundleFeed: bundleFeed),
      bundleFeed)
  }

  func testATestInstancePrefersItsLaunchFeedOverTheDefault() {
    XCTAssertEqual(UpdateFeedPolicy.override(testInstance: true, instanceFeed: "http://127.0.0.1:9/a.xml", defaultsFeed: "https://b/a.xml"), "http://127.0.0.1:9/a.xml")
    XCTAssertEqual(UpdateFeedPolicy.override(testInstance: true, instanceFeed: nil, defaultsFeed: "https://b/a.xml"), "https://b/a.xml")
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: true, instanceFeed: nil, defaultsFeed: nil))
  }

  func testAnIsolatedInstanceIsOffUnlessItsLaunchNamesAFeed() {
    XCTAssertTrue(UpdateFeedPolicy.isOff(isolated: true, testInstance: true, instanceFeed: nil))
    XCTAssertFalse(UpdateFeedPolicy.isOff(isolated: true, testInstance: true, instanceFeed: "http://127.0.0.1:9/a.xml"))
    XCTAssertTrue(UpdateFeedPolicy.isOff(isolated: true, testInstance: false, instanceFeed: "https://evil.example/a.xml"))
    XCTAssertFalse(UpdateFeedPolicy.isOff(isolated: false, testInstance: false, instanceFeed: nil))
  }

  func testTheACUpdateFeedURLDefaultAloneNeverTurnsAnIsolatedInstanceOn() {
    let defaultsFeed = "https://b/a.xml"
    XCTAssertTrue(UpdateFeedPolicy.isOff(isolated: true, testInstance: true, instanceFeed: nil))
    XCTAssertEqual(UpdateFeedPolicy.feed(testInstance: true, background: false, instanceFeed: nil, defaultsFeed: defaultsFeed, bundleFeed: bundleFeed), defaultsFeed)
  }

  func testTheFeedIsTheValidatedBundleFeedOnANormalLaunch() {
    XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: false, background: false, instanceFeed: nil, defaultsFeed: nil, bundleFeed: bundleFeed), bundleFeed)
    XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: false, background: false, instanceFeed: nil, defaultsFeed: nil, bundleFeed: " \(bundleFeed)\n"), bundleFeed)
    XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: false, background: true, instanceFeed: nil, defaultsFeed: nil, bundleFeed: bundleFeed), UpdateFeedPolicy.backgroundFeed)
    XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: true, background: true, instanceFeed: "http://127.0.0.1:9/a.xml", defaultsFeed: nil, bundleFeed: bundleFeed), "http://127.0.0.1:9/a.xml")
  }

  func testAnUnusableFeedGivesSparkleAnEmptyStringSoItFallsBackToNothing() {
    for bundle in [nil, "", "http://ardia.dev/appcast.xml", "file:///tmp/appcast.xml"] as [String?] {
      XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: false, background: false, instanceFeed: nil, defaultsFeed: nil, bundleFeed: bundle), "", String(describing: bundle))
    }
    XCTAssertEqual(UpdateFeedPolicy.sparkleFeed(testInstance: true, background: false, instanceFeed: "http://ardia.dev/a.xml", defaultsFeed: nil, bundleFeed: bundleFeed), "")
  }

  func testASUFeedURLUserDefaultCanNeverReplaceTheProductionFeed() {
    let defaults = scratchDefaults()
    defaults.set(planted, forKey: "SUFeedURL")
    XCTAssertEqual(sparkle296FeedLookup(delegate: nil, userDefaults: defaults, infoPlist: bundleFeed)?.absoluteString, planted, "a nil delegate answer lets the default win")
    let cases: [(testInstance: Bool, background: Bool, bundle: String?)] = [
      (false, false, bundleFeed), (false, true, bundleFeed), (true, false, bundleFeed), (true, true, bundleFeed),
      (false, false, nil), (false, false, "http://ardia.dev/appcast.xml"), (true, false, nil),
    ]
    for c in cases {
      let delegate = UpdateFeedPolicy.sparkleFeed(testInstance: c.testInstance, background: c.background, instanceFeed: nil, defaultsFeed: nil, bundleFeed: c.bundle)
      let used = sparkle296FeedLookup(delegate: delegate, userDefaults: defaults, infoPlist: c.bundle)?.absoluteString
      XCTAssertNotEqual(used, planted, "\(c)")
      XCTAssertEqual(used, delegate.isEmpty ? nil : delegate, "\(c)")
    }
  }

  func testOnlyHTTPSOutsideATestInstance() {
    XCTAssertTrue(UpdateFeedPolicy.accepts("https://ardia.dev/appcast.xml", testInstance: false))
    XCTAssertTrue(UpdateFeedPolicy.accepts("HTTPS://ardia.dev/appcast.xml", testInstance: false))
    XCTAssertFalse(UpdateFeedPolicy.accepts("http://127.0.0.1:8080/appcast.xml", testInstance: false))
    XCTAssertFalse(UpdateFeedPolicy.accepts("http://ardia.dev/appcast.xml", testInstance: false))
  }

  func testATestInstanceMayUsePlainHTTPOnlyOnLoopback() {
    XCTAssertTrue(UpdateFeedPolicy.accepts("http://127.0.0.1:8080/appcast.xml", testInstance: true))
    XCTAssertTrue(UpdateFeedPolicy.accepts("http://localhost:8080/appcast.xml", testInstance: true))
    XCTAssertTrue(UpdateFeedPolicy.accepts("http://[::1]:8080/appcast.xml", testInstance: true))
    XCTAssertFalse(UpdateFeedPolicy.accepts("http://ardia.dev/appcast.xml", testInstance: true))
    XCTAssertFalse(UpdateFeedPolicy.accepts("http://127.0.0.1.evil.example/appcast.xml", testInstance: true))
  }

  func testMalformedAndOtherSchemesAreRefused() {
    for feed in ["", "appcast.xml", "file:///tmp/appcast.xml", "ftp://ardia.dev/appcast.xml", "https://", "javascript:alert(1)", "https:///appcast.xml"] {
      XCTAssertFalse(UpdateFeedPolicy.accepts(feed, testInstance: true), feed)
      XCTAssertFalse(UpdateFeedPolicy.accepts(feed, testInstance: false), feed)
    }
  }
}
