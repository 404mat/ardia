import ArdiaBrowser
import Foundation
import Testing
@testable import PhoneTalkToMe

@MainActor
struct TalkToMeTests {
  @Test func cancelledSpeakerLoadCannotReplaceOrClearTheSharedLoad() async throws {
    let loader = TalkSpeakerLoad<Int>()
    let firstLoad = VoiceLoad()
    let nextLoad = VoiceLoad()
    var firstArrivals = firstLoad.arrivals.stream.makeAsyncIterator()
    var nextArrivals = nextLoad.arrivals.stream.makeAsyncIterator()
    var configured: [Int] = []

    func load(_ speaker: Int, after gate: VoiceLoad? = nil) async throws -> Int {
      let loaded = try await loader.load(
        input: { speaker },
        make: { speaker in
          try await gate?.value()
          return speaker
        },
        configure: { configured.append($0) }
      )
      #expect(loader.speaker == loaded)
      return loaded
    }

    let cancelled = Task { try await load(1, after: firstLoad) }
    await firstArrivals.next()
    loader.cancel()

    let replacement = Task { try await load(2, after: nextLoad) }
    await nextArrivals.next()
    firstLoad.finish(failing: false)
    await #expect(throws: CancellationError.self) { try await cancelled.value }
    #expect(loader.speaker == nil)
    #expect(configured.isEmpty)
    #expect(loader.isLoading)

    let joining = AsyncStream<Void>.makeStream()
    var joinArrivals = joining.stream.makeAsyncIterator()
    let waiter = Task {
      joining.continuation.yield(())
      return try await load(3)
    }
    await joinArrivals.next()
    nextLoad.finish(failing: false)
    #expect(try await replacement.value == 2)
    #expect(try await waiter.value == 2)
    #expect(loader.speaker == 2)
    #expect(configured == [2])
    #expect(!loader.isLoading)
  }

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
