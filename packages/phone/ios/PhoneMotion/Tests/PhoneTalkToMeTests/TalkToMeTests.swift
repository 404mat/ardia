import ArdiaBrowser
import Foundation
import Testing
@testable import PhoneTalkToMe

@MainActor
struct TalkToMeTests {
  @Test func pausingAndResumingWhileTheVoiceLoadsSettlesTheReadingOnce() async {
    for fails in [false, true] {
      let load = VoiceLoad()
      var arrivals = load.arrivals.stream.makeAsyncIterator()
      let readings = TalkReadings()
      var listening = EarListening()
      var played = 0
      var failures = 0
      var tasks: [Task<Void, Never>] = []
      func perform(_ command: EarListening.Command) {
        switch command {
        case .start, .resume:
          tasks.append(readings.start(
            load: { try await load.value() },
            setVoice: { _ in },
            settled: {},
            play: { _ in if listening.isPlaying { played += 1 } },
            failed: {
              failures += 1
              listening.routeFailed()
            }
          ))
        case .reroute, .pause, .none:
          break
        }
      }
      _ = listening.answerReady()
      perform(listening.toggleSpeaker())
      await arrivals.next()
      perform(listening.toggleSpeaker())
      perform(listening.toggleSpeaker())
      await arrivals.next()
      load.finish(failing: fails)
      for task in tasks { await task.value }
      #expect(played == (fails ? 0 : 1))
      #expect(failures == (fails ? 1 : 0))
    }
  }

  @Test func theFooterOmitsTheDownloadPromiseWhenTheVoiceIsInstalled() {
    let promise = "Turning it on downloads the voice"
    #expect(!TalkToMeCopy.footer(isOn: false, download: .ready(bytes: 120_000_000)).contains(promise))
    #expect(!TalkToMeCopy.footer(isOn: false, download: .ready(bytes: nil)).contains(promise))
    #expect(TalkToMeCopy.footer(isOn: false, download: .absent(bytes: 120_000_000)).contains("\(promise) (\(TalkToMeCopy.size(120_000_000)))."))
  }
}

@MainActor
private final class VoiceLoad {
  let arrivals = AsyncStream<Void>.makeStream()
  private var waiting: [CheckedContinuation<Void, Error>] = []

  func value() async throws {
    try await withCheckedThrowingContinuation { continuation in
      waiting.append(continuation)
      arrivals.continuation.yield(())
    }
  }

  func finish(failing: Bool) {
    let result: Result<Void, Error> = failing ? .failure(URLError(.notConnectedToInternet)) : .success(())
    for continuation in waiting { continuation.resume(with: result) }
    waiting = []
  }
}
