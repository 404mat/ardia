import Foundation
import XCTest
@testable import ArdiaSyncCore

private final class HeldAttempt: RecoveryGrantAttempt {
  var done: ((Bool) -> Void)?
  var cancelled = false

  func start(_ done: @escaping (Bool) -> Void) { self.done = done }
  func cancel() { cancelled = true }
  func answer(_ granted: Bool) { done?(granted) }
}

private final class Attempts {
  var made: [HeldAttempt] = []
  var time: UInt64 = 1_000

  func grant(validity: UInt64 = 60 * NSEC_PER_SEC) -> RecoveryGrant {
    RecoveryGrant(validity: validity, now: { [unowned self] in self.time }) { [unowned self] in
      let attempt = HeldAttempt()
      self.made.append(attempt)
      return attempt
    }
  }
}

final class RecoveryGrantTests: XCTestCase {
  func testOnePromptAnswersEveryWaiterAndTheGrantHoldsUntilItExpires() {
    let attempts = Attempts()
    let grant = attempts.grant(validity: 60)
    var answers: [RecoveryGrant.Epochs?] = []
    grant.confirm { answers.append($0) }
    grant.confirm { answers.append($0) }
    XCTAssertEqual(attempts.made.count, 1)
    attempts.made[0].answer(true)
    XCTAssertEqual(answers, [grant.epochs, grant.epochs])
    grant.confirm { answers.append($0) }
    XCTAssertEqual(attempts.made.count, 1, "a live grant answers without a second prompt")
    attempts.time += 60
    XCTAssertFalse(grant.isValid(grant.epochs))
    grant.confirm { answers.append($0) }
    XCTAssertEqual(attempts.made.count, 2, "an expired grant asks again")
  }

  func testDenialDisclosesNothing() {
    let attempts = Attempts()
    let grant = attempts.grant()
    var answer: RecoveryGrant.Epochs?? = .none
    grant.confirm { answer = $0 }
    attempts.made[0].answer(false)
    XCTAssertEqual(answer, .some(nil))
    XCTAssertNil(grant.disclose(grant.epochs) { "words" })
  }

  func testRevokingSettlesWaitersOnceCancelsThePromptAndALateAnswerArmsNothing() {
    for reason in [RecoveryGrant.Revocation.dismissed, .locked, .slept, .keyChanged] {
      let attempts = Attempts()
      let grant = attempts.grant()
      var answers: [RecoveryGrant.Epochs?] = []
      grant.confirm { answers.append($0) }
      let before = grant.epochs
      grant.revoke(reason)
      XCTAssertTrue(attempts.made[0].cancelled, "\(reason) cancels the prompt")
      XCTAssertEqual(answers.count, 1)
      XCTAssertNil(answers[0] ?? nil)
      attempts.made[0].answer(true)
      XCTAssertEqual(answers.count, 1, "\(reason): a late answer settles nobody twice")
      XCTAssertFalse(grant.isValid(grant.epochs), "\(reason): a late answer from an older epoch never arms the grant")
      XCTAssertNil(grant.disclose(before) { "words" })
      XCTAssertNotEqual(grant.epochs.disclosure, before.disclosure)
      XCTAssertEqual(grant.epochs.key == before.key, reason != .keyChanged)
    }
  }

  func testALateAnswerFromAnOlderPromptNeverAnswersTheNewerOne() {
    let attempts = Attempts()
    let grant = attempts.grant()
    grant.confirm { _ in }
    grant.revoke(.dismissed)
    var newer: RecoveryGrant.Epochs?? = .none
    grant.confirm { newer = $0 }
    XCTAssertEqual(attempts.made.count, 2)
    attempts.made[0].answer(true)
    XCTAssertEqual(newer, .none, "the older prompt's answer leaves the newer prompt waiting")
    XCTAssertFalse(grant.isValid(grant.epochs))
    attempts.made[1].answer(true)
    XCTAssertEqual(newer, .some(grant.epochs))
  }

  func testRevokingAGrantedSessionStopsTheNextDisclosure() {
    let attempts = Attempts()
    let grant = attempts.grant()
    var epochs: RecoveryGrant.Epochs?
    grant.confirm { epochs = $0 }
    attempts.made[0].answer(true)
    let granted = try! XCTUnwrap(epochs)
    XCTAssertEqual(grant.disclose(granted) { "words" }, "words")
    grant.revoke(.locked)
    XCTAssertNil(grant.disclose(granted) { "words" })
  }

  func testAKeyChangeRevokesOnlyWhenTheKeyChanged() {
    let attempts = Attempts()
    let grant = attempts.grant()
    grant.confirm { _ in }
    attempts.made[0].answer(true)
    let before = grant.epochs
    XCTAssertFalse(grant.changeKey { false })
    XCTAssertEqual(grant.epochs, before)
    XCTAssertTrue(grant.isValid(before))
    XCTAssertTrue(grant.changeKey { true })
    XCTAssertEqual(grant.epochs.key, before.key + 1)
    XCTAssertFalse(grant.isValid(grant.epochs))
    XCTAssertNil(grant.disclose(before) { "old words" })
  }

  func testConfirmingForAPanelThatOutlivedARevocationAnswersNothingWithoutAPrompt() {
    let attempts = Attempts()
    let grant = attempts.grant()
    let beforePanel = grant.epochs
    grant.revoke(.slept)
    var answer: RecoveryGrant.Epochs?? = .none
    grant.confirm(expecting: beforePanel) { answer = $0 }
    XCTAssertEqual(answer, .some(nil))
    XCTAssertTrue(attempts.made.isEmpty)
  }

  func testAPanelWhoseGrantOnlyExpiredAsksAgainAndDiscloses() {
    let attempts = Attempts()
    let grant = attempts.grant(validity: 10)
    grant.confirm { _ in }
    attempts.made[0].answer(true)
    let beforePanel = grant.epochs
    attempts.time += 10
    var answer: RecoveryGrant.Epochs?
    grant.confirm(expecting: beforePanel) { answer = $0 }
    XCTAssertEqual(attempts.made.count, 2)
    attempts.made[1].answer(true)
    XCTAssertEqual(answer, beforePanel)
    XCTAssertEqual(grant.disclose(beforePanel) { "kit" }, "kit")
  }

  func testRevocationWaitsForADisclosureInProgress() {
    let attempts = Attempts()
    let grant = attempts.grant()
    var epochs: RecoveryGrant.Epochs?
    grant.confirm { epochs = $0 }
    attempts.made[0].answer(true)
    let granted = try! XCTUnwrap(epochs)
    let inside = DispatchSemaphore(value: 0)
    let release = DispatchSemaphore(value: 0)
    let revoked = expectation(description: "revoked")
    var order: [String] = []
    let orderLock = NSLock()
    DispatchQueue.global().async {
      _ = grant.disclose(granted) { () -> String in
        inside.signal()
        release.wait()
        orderLock.lock()
        order.append("disclosed")
        orderLock.unlock()
        return "words"
      }
    }
    inside.wait()
    DispatchQueue.global().async {
      grant.revoke(.locked)
      orderLock.lock()
      order.append("revoked")
      orderLock.unlock()
      revoked.fulfill()
    }
    Thread.sleep(forTimeInterval: 0.05)
    release.signal()
    wait(for: [revoked], timeout: 5)
    XCTAssertEqual(order, ["disclosed", "revoked"])
    XCTAssertNil(grant.disclose(granted) { "words" })
  }

  func testAnAttemptThatAnswersAtOnceStillGrants() {
    final class Immediate: RecoveryGrantAttempt {
      func start(_ done: @escaping (Bool) -> Void) { done(true) }
      func cancel() {}
    }
    let grant = RecoveryGrant { Immediate() }
    var answer: RecoveryGrant.Epochs?
    grant.confirm { answer = $0 }
    XCTAssertEqual(answer, grant.epochs)
  }

  func testRecoveryKitFormatsAreExactlyPdfAndText() {
    XCTAssertEqual(RecoveryKitFormat(rawValue: "pdf"), .pdf)
    XCTAssertEqual(RecoveryKitFormat(rawValue: "text"), .text)
    for unknown in ["", "PDF", "txt", "html", "pdf ", "../pdf"] { XCTAssertNil(RecoveryKitFormat(rawValue: unknown), unknown) }
    XCTAssertEqual(RecoveryKitFormat.pdf.fileName, RecoveryKit.pdfName)
    XCTAssertEqual(RecoveryKitFormat.text.fileName, RecoveryKit.textName)
  }
}
