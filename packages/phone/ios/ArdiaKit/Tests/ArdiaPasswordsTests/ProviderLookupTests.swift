import CryptoKit
import Foundation
import Testing
@testable import ArdiaPasswords

@Suite struct ProviderLookupTests {
  @Test func round5_aLookupThatNeverAnswersIsUnknown() async {
    let started = ContinuousClock.now
    #expect(await ProviderLookup { try? await Task.sleep(for: .seconds(60)); return true }.state(epoch: 0, within: 0.05) == .unknown)
    #expect(ContinuousClock.now - started < .seconds(5))
    #expect(await ProviderLookup { true }.state(epoch: 0, within: 5) == .on)
    #expect(await ProviderLookup { false }.state(epoch: 0, within: 5) == .off)
  }

  @Test func round7_blocker3_anAnswerFromALookupThatBeganInAnOlderEpochIsNeverUsed() async {
    let reads = EventLog()
    let slowOn = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      if reads.count("read") == 1 {
        await slowOn.wait()
        return true
      }
      return false
    }
    let before = Task { await lookup.state(epoch: 0, within: 5) }
    for _ in 0..<100_000 where reads.count("read") == 0 { await Task.yield() }
    let after = Task { await lookup.state(epoch: 1, within: 5) }
    for _ in 0..<100_000 where await lookup.waiters < 2 { await Task.yield() }
    slowOn.release()
    #expect(await before.value == .on, "the caller of the old epoch gets its own answer")
    #expect(await after.value == .off, "a caller of the new epoch waits for the old read to end and reads again")
    #expect(reads.count("read") == 2)
  }

  @Test func round7_blocker3_aNativeCallThatNeverAnswersDoesNotBlockLaterCallers() async {
    let reads = EventLog()
    let never = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      if reads.count("read") == 1 { await never.wait() }
      return true
    }
    #expect(await lookup.state(epoch: 0, within: 0.05) == .unknown)
    #expect(await lookup.state(epoch: 0, within: 5) == .on, "a later caller starts a fresh read")
    #expect(reads.count("read") == 2)
    #expect(await lookup.waiters == 0)
    never.release()
  }

  @Test func round7_atMostOneAbandonedReadStaysOutstanding() async {
    let reads = EventLog()
    let answer = Gate()
    let lookup = ProviderLookup {
      reads.add("read")
      await answer.wait()
      return true
    }
    for _ in 0..<20 {
      #expect(await lookup.state(epoch: 0, within: 0.01) == .unknown)
    }
    #expect(reads.count("read") == 2, "one abandoned read and one running read, however many callers time out")
    #expect(await lookup.nativeReadsInFlight == 2)
    #expect(await lookup.waiters == 0, "a caller that timed out leaves nothing waiting")
    async let shared = lookup.state(epoch: 0, within: 5)
    for _ in 0..<1000 where await lookup.waiters == 0 { await Task.yield() }
    answer.release()
    #expect(await shared == .on && reads.count("read") == 2)
    for _ in 0..<1000 where await lookup.nativeReadsInFlight > 0 { await Task.yield() }
    #expect(await lookup.state(epoch: 0, within: 5) == .on && reads.count("read") == 3, "a finished read starts fresh")
  }

  @Test func round5_finding7_noIdentityRegistrySymbolsRemain() throws {
    let roots = ["packages/phone/ios", "apps/phone/ios/AutoFill"].map { RepoFiles.root.appending(path: $0) }
    var found: [String] = []
    for root in roots {
      let walker = FileManager.default.enumerator(at: root, includingPropertiesForKeys: nil)
      while let url = walker?.nextObject() as? URL {
        guard url.pathExtension == "swift", !url.path.contains("/Tests/"), let text = try? String(contentsOf: url, encoding: .utf8) else { continue }
        for symbol in ["IdentityRegistry", "replaceCredentialIdentities", "removeAllCredentialIdentities", "removeCredentialIdentities", "ArdiaLoginsRegisterIdentities", "ASPasswordCredentialIdentity("] where text.contains(symbol) {
          found.append("\(url.lastPathComponent): \(symbol)")
        }
      }
    }
    #expect(found == [])
  }
}
