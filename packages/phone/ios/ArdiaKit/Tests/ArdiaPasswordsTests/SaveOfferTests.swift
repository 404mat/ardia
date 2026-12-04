import Foundation
import Testing
@testable import ArdiaPasswords

@Suite struct SaveOfferTests {
  static let origin = "https://shop.example"
  static let token = "0123456789abcdef0123456789abcdef"
  static let armed = "fedcba9876543210fedcba9876543210"

  static func row(_ username: String, sealed: String, origin: String = origin, owner: String = "work") -> IndexEntry {
    IndexEntry(id: LoginRecords.recordId(owner: owner, origin: origin, username: username), owner: owner, profile: "Work", origin: origin, username: username, sealed: sealed)
  }

  static func submit(_ username: Any, _ password: Any) -> [String: Any] {
    ["kind": "submit", "armed": armed, "field": token, "username": username, "password": password]
  }

  @Test func decidesSaveUpdateOrNothingFromThatProfilesRowsForThatExactOrigin() {
    let old = TestSealer.seal("old", origin: Self.origin, username: "ann")
    let new = TestSealer.seal("new", origin: Self.origin, username: "ann")
    let rows = [Self.row("ann", sealed: old), Self.row("ann", sealed: new, origin: "https://other.example"), Self.row("ann", sealed: new, owner: "home")]
    func decide(_ username: String, _ sealed: String, owner: String = "work", in entries: [IndexEntry]? = rows) -> SaveOffer.Decision {
      SaveOffer.decide(entries, owner: owner, origin: Self.origin, username: username, sealed: sealed)
    }
    #expect(decide("ann", old) == .nothing)
    #expect(decide("ann", new) == .update)
    #expect(decide("ann", new, owner: "home") == .nothing)
    #expect(decide("ann", old, owner: "home") == .update)
    #expect(decide("ann", old, owner: "personal") == .save)
    #expect(decide("bob", new) == .save)
    #expect(decide("", new) == .save)
    #expect(decide("ann", new, in: []) == .save)
    #expect(decide("ann", old, in: nil) == .save)
    let composed = TestSealer.seal("old", origin: Self.origin, username: "\u{e9}")
    #expect(decide("e\u{301}", composed, in: [Self.row("\u{e9}", sealed: composed)]) == .save)
    var budget = SaveOffer.Budget(document: 1)
    var charges: [Bool] = []
    for second in 0..<7 { charges.append(budget.charge(at: Double(second))) }
    charges.append(budget.charge(at: 10.5))
    #expect(charges == [true, true, true, true, true, false, false, true])
  }

  @Test func watchesOnlyAnOpenTabOnAnHttpsOriginWithEverySwitchOnAndNotNeverSaved() {
    func watched(isPrivate: Bool = false, url: String? = "https://Shop.example/login?next=1", live: Bool = true, offers: Bool = true, never: [String] = []) -> String? {
      SaveOffer.watchedOrigin(isPrivate: isPrivate, committedURL: url, loginsLive: live, offersToSave: offers, neverSaved: never)
    }
    #expect(watched() == Self.origin)
    #expect(watched(url: "https://shop.example:8443/a") == "https://shop.example:8443")
    #expect(watched(isPrivate: true) == nil)
    #expect(watched(live: false) == nil)
    #expect(watched(offers: false) == nil)
    #expect(watched(never: [Self.origin]) == nil)
    #expect(watched(never: ["https://other.example"]) == Self.origin)
    #expect(watched(url: "http://shop.example/login") == nil)
    #expect(watched(url: "https://user:pass@shop.example/") == nil)
    #expect(watched(url: nil) == nil)
  }

  @Test func parsesOnlyWellFormedArmedReportsAndDropsEverySharedHostileInput() {
    guard case .submitted(let armed, let kept)? = SubmissionReport.parse(Self.submit("ann@shop.example", "hunter2")) else {
      Issue.record("a plain report did not parse")
      return
    }
    #expect(armed == Self.armed && kept.field == Self.token && kept.username == "ann@shop.example" && kept.passwordText() == "hunter2")
    kept.wipe()
    #expect(kept.isWiped && kept.passwordText() == nil)
    let gone = SubmissionReport.parse(["kind": "gone", "armed": Self.armed, "field": Self.token])
    if case .gone(let armed, let field)? = gone { #expect(armed == Self.armed && field == Self.token) } else { Issue.record("a gone report did not parse") }
    for shown in [true, false] {
      if case .form(let armed, let seen)? = SubmissionReport.parse(["kind": "form", "armed": Self.armed, "shown": shown]) { #expect(armed == Self.armed && seen == shown) } else { Issue.record("a form report did not parse") }
    }
    #expect(SubmissionReport.parse(["kind": "form", "armed": Self.armed, "shown": 1]) == nil && SubmissionReport.parse(["kind": "form", "armed": Self.armed, "shown": "true"]) == nil)
    #expect(SubmissionReport.parse(["kind": "form", "armed": Self.armed, "shown": false, "field": Self.token]) == nil && SubmissionReport.parse(["kind": "form", "shown": false]) == nil)
    #expect(SubmissionReport.parse(nil) == nil && SubmissionReport.parse("submit") == nil && SubmissionReport.parse([Self.token]) == nil)
    var unarmed = Self.submit("ann", "pw")
    unarmed["armed"] = nil
    var extra = Self.submit("ann", "pw")
    extra["origin"] = "https://evil.example"
    var upper = Self.submit("ann", "pw")
    upper["armed"] = Self.armed.uppercased()
    let refused: [[String: Any]] = [
      unarmed, extra, upper, Self.submit("ann", ""), Self.submit("ann", String(repeating: "a", count: 4097)), Self.submit("ann", String(repeating: "\u{e9}", count: 2049)),
      Self.submit(String(repeating: "a", count: 513), "pw"), Self.submit(String(repeating: "/", count: 257), "pw"), Self.submit("ann", 1),
      Self.submit("ann", NSString(characters: [0xD800], length: 1)), ["kind": "gone", "field": Self.token], ["kind": "gone", "armed": Self.armed, "field": Self.token, "username": "ann"],
    ]
    #expect(refused.allSatisfy { SubmissionReport.parse($0) == nil })
    var tried = 0
    for hostile in HostileCorpus.strings {
      for body in [["kind": hostile, "armed": Self.armed, "field": Self.token], ["kind": "gone", "armed": hostile, "field": Self.token], ["kind": "gone", "armed": Self.armed, "field": hostile]] where SubmissionReport.parse(body) != nil {
        #expect(["submit", "gone"].contains(hostile) || hostile == Self.token || hostile == Self.armed, "\(hostile.debugDescription)")
      }
      for body in [Self.submit(hostile, "pw"), Self.submit("ann", hostile)] {
        tried += 1
        guard case .submitted(_, let submission)? = SubmissionReport.parse(body) else { continue }
        #expect(LoginRecords.usernameFits(submission.username), "\(hostile.debugDescription)")
        let password = submission.passwordText() ?? ""
        #expect(!password.isEmpty && password.utf8.count <= SealedPassword.longestPassword && [hostile, "pw"].contains(password), "\(hostile.debugDescription)")
        #expect([hostile, "ann"].contains(submission.username))
      }
    }
    #expect(tried > 100)
  }
}
