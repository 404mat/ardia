import Foundation
import Testing
@testable import ArdiaPasswords

@Suite struct SaveOfferTests {
  static let origin = "https://shop.example"
  static let token = "0123456789abcdef0123456789abcdef"

  static func row(_ username: String, sealed: String, origin: String = origin) -> IndexEntry {
    IndexEntry(id: LoginRecords.recordId(owner: "owner", origin: origin, username: username), owner: "owner", profile: "Work", origin: origin, username: username, sealed: sealed)
  }

  @Test func decidesSaveUpdateOrNothingFromTheMirrorRowsForThatExactOrigin() {
    let old = TestSealer.seal("old", origin: Self.origin, username: "ann")
    let new = TestSealer.seal("new", origin: Self.origin, username: "ann")
    let rows = [Self.row("ann", sealed: old), Self.row("ann", sealed: new, origin: "https://other.example")]
    #expect(SaveOffer.decide(rows, origin: Self.origin, username: "ann", sealed: old) == .nothing)
    #expect(SaveOffer.decide(rows, origin: Self.origin, username: "ann", sealed: new) == .update)
    #expect(SaveOffer.decide(rows, origin: Self.origin, username: "bob", sealed: new) == .save)
    #expect(SaveOffer.decide(rows, origin: Self.origin, username: "", sealed: new) == .save)
    #expect(SaveOffer.decide([], origin: Self.origin, username: "ann", sealed: new) == .save)
    #expect(SaveOffer.decide(nil, origin: Self.origin, username: "ann", sealed: old) == .save)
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

  @Test func keepsTheNeverListAndTheSwitchOnDiskCappedOldestFirst() throws {
    let files = LoginFiles(directory: FileManager.default.temporaryDirectory.appending(path: "save-offer-\(UUID().uuidString)", directoryHint: .isDirectory))
    defer { try? FileManager.default.removeItem(at: files.directory) }
    #expect(files.offersToSave)
    try files.setOffersToSave(false)
    #expect(!files.offersToSave)
    try files.setOffersToSave(true)
    #expect(files.offersToSave)
    var list: [String] = []
    for index in 0..<(SaveOffer.mostNeverSaved + 3) { list = SaveOffer.neverSaving("https://site\(index).example", in: list) }
    list = SaveOffer.neverSaving("https://site10.example", in: list)
    #expect(list.count == SaveOffer.mostNeverSaved)
    #expect(list.first == "https://site3.example" && list.last == "https://site10.example")
    try files.setNeverSaved(list + ["http://shop.example", "javascript:alert(1)"])
    #expect(files.neverSaved == list)
    try files.setNeverSaved([])
    #expect(files.neverSaved.isEmpty)
    var budget = SaveOffer.Budget()
    var charges: [Bool] = []
    for second in 0..<7 { charges.append(budget.charge(at: Double(second))) }
    charges.append(budget.charge(at: 10.5))
    #expect(charges == [true, true, true, true, true, false, false, true])
  }

  @Test func parsesOnlyWellFormedReportsAndDropsEverySharedHostileInput() {
    guard case .submitted(let kept)? = SubmissionReport.parse(["kind": "submit", "field": Self.token, "username": "ann@shop.example", "password": "hunter2"]) else {
      Issue.record("a plain report did not parse")
      return
    }
    #expect(kept.username == "ann@shop.example" && kept.passwordText() == "hunter2")
    kept.wipe()
    #expect(kept.isWiped && kept.passwordText() == nil)
    let gone = SubmissionReport.parse(["kind": "gone", "field": Self.token])
    if case .gone(let field)? = gone { #expect(field == Self.token) } else { Issue.record("a gone report did not parse") }
    #expect(SubmissionReport.parse(nil) == nil && SubmissionReport.parse("submit") == nil && SubmissionReport.parse([Self.token]) == nil)
    let refused: [[String: Any]] = [
      ["kind": "submit", "field": Self.token, "username": "ann", "password": ""],
      ["kind": "submit", "field": Self.token, "username": "ann", "password": String(repeating: "a", count: 4097)],
      ["kind": "submit", "field": Self.token, "username": String(repeating: "a", count: 513), "password": "pw"],
      ["kind": "submit", "field": Self.token, "username": "ann", "password": "pw", "origin": "https://evil.example"],
      ["kind": "submit", "field": Self.token, "username": "ann", "password": 1],
      ["kind": "submit", "field": Self.token.uppercased(), "username": "ann", "password": "pw"],
      ["kind": "submit", "field": Self.token, "username": "ann", "password": NSString(characters: [0xD800], length: 1)],
      ["kind": "gone", "field": Self.token, "username": "ann"],
    ]
    #expect(refused.allSatisfy { SubmissionReport.parse($0) == nil })
    var tried = 0
    for hostile in HostileCorpus.strings {
      for body in [["kind": hostile, "field": Self.token], ["kind": "gone", "field": hostile]] where SubmissionReport.parse(body) != nil {
        #expect(["submit", "gone"].contains(hostile) || hostile == Self.token, "\(hostile.debugDescription)")
      }
      for body in [["kind": "submit", "field": Self.token, "username": hostile, "password": "pw"], ["kind": "submit", "field": Self.token, "username": "ann", "password": hostile]] {
        tried += 1
        guard case .submitted(let submission)? = SubmissionReport.parse(body) else { continue }
        #expect(LoginRecords.usernameFits(submission.username) && submission.username.utf16.count <= SubmissionReport.longestUsername, "\(hostile.debugDescription)")
        let password = submission.passwordText() ?? ""
        #expect(!password.isEmpty && password.utf8.count <= SealedPassword.longestPassword && [hostile, "pw"].contains(password), "\(hostile.debugDescription)")
        #expect([hostile, "ann"].contains(submission.username))
      }
    }
    #expect(tried > 100)
  }
}
