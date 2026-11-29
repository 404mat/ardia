import XCTest
@testable import ArdiaUpdaterCore

final class UpdateFeedPolicyTests: XCTestCase {
  func testADistributionBuildIgnoresEveryOverride() {
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: false, instanceFeed: "https://evil.example/appcast.xml", defaultsFeed: nil))
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: false, instanceFeed: nil, defaultsFeed: "https://evil.example/appcast.xml"))
  }

  func testATestInstancePrefersItsLaunchFeedOverTheDefault() {
    XCTAssertEqual(UpdateFeedPolicy.override(testInstance: true, instanceFeed: "http://127.0.0.1:9/a.xml", defaultsFeed: "https://b/a.xml"), "http://127.0.0.1:9/a.xml")
    XCTAssertEqual(UpdateFeedPolicy.override(testInstance: true, instanceFeed: nil, defaultsFeed: "https://b/a.xml"), "https://b/a.xml")
    XCTAssertNil(UpdateFeedPolicy.override(testInstance: true, instanceFeed: nil, defaultsFeed: nil))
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
