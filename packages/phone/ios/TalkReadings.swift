import Foundation

@MainActor
final class TalkReadings {
  private var newest = 0

  func cancel() {
    newest += 1
  }

  @discardableResult
  func start<Speaker>(
    load: @escaping @MainActor () async throws -> Speaker,
    setVoice: @escaping @MainActor (Speaker) async throws -> Void,
    settled: @escaping @MainActor () -> Void,
    play: @escaping @MainActor (Speaker) -> Void,
    failed: @escaping @MainActor () -> Void
  ) -> Task<Void, Never> {
    newest += 1
    let reading = newest
    return Task {
      do {
        let speaker = try await load()
        guard newest == reading else { return }
        try await setVoice(speaker)
        guard newest == reading else { return }
        settled()
        play(speaker)
      } catch {
        guard newest == reading else { return }
        settled()
        failed()
      }
    }
  }
}
