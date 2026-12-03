import ActivityKit
import AppIntents
import ArdiaBrowser
import SwiftUI
import WidgetKit

struct CancelDownloadIntent: LiveActivityIntent {
  static let title: LocalizedStringResource = "Cancel Download"
  static let isDiscoverable = false

  @Parameter(title: "Download")
  var downloadID: String

  init() {}

  init(downloadID: String) {
    self.downloadID = downloadID
  }

  func perform() async throws -> some IntentResult {
    .result()
  }
}

struct DownloadActivityWidget: Widget {
  var body: some WidgetConfiguration {
    ActivityConfiguration(for: DownloadActivityAttributes.self) { context in
      DownloadLockScreen(attributes: context.attributes, state: context.state)
        .padding(16)
    } dynamicIsland: { context in
      DynamicIsland {
        DynamicIslandExpandedRegion(.leading) {
          DownloadGlyph(phase: context.state.phase)
            .font(.title2)
        }
        DynamicIslandExpandedRegion(.trailing) {
          if let fraction = context.state.fraction, context.state.phase == .running {
            Text(fraction, format: .percent.precision(.fractionLength(0)))
              .font(.headline.monospacedDigit())
          }
        }
        DynamicIslandExpandedRegion(.center) {
          Text(context.attributes.title)
            .font(.headline)
            .lineLimit(1)
        }
        DynamicIslandExpandedRegion(.bottom) {
          DownloadProgressRow(attributes: context.attributes, state: context.state)
        }
      } compactLeading: {
        DownloadGlyph(phase: context.state.phase)
      } compactTrailing: {
        DownloadRing(state: context.state)
      } minimal: {
        DownloadRing(state: context.state)
      }
    }
  }
}

private struct DownloadLockScreen: View {
  let attributes: DownloadActivityAttributes
  let state: DownloadActivityAttributes.ContentState

  var body: some View {
    VStack(alignment: .leading, spacing: 8) {
      HStack(spacing: 10) {
        DownloadGlyph(phase: state.phase)
          .font(.title3)
        VStack(alignment: .leading, spacing: 2) {
          Text(state.phase == .running ? attributes.title : state.detail ?? attributes.title)
            .font(.headline)
            .lineLimit(1)
          if let subtitle = state.phase == .running ? attributes.site : state.phase == .done ? attributes.title : nil {
            Text(subtitle)
              .font(.subheadline)
              .foregroundStyle(.secondary)
              .lineLimit(1)
          }
        }
      }
      DownloadProgressRow(attributes: attributes, state: state)
    }
  }
}

private struct DownloadProgressRow: View {
  let attributes: DownloadActivityAttributes
  let state: DownloadActivityAttributes.ContentState

  var body: some View {
    if state.phase == .running {
      HStack(spacing: 12) {
        VStack(alignment: .leading, spacing: 4) {
          if let fraction = state.fraction {
            ProgressView(value: fraction)
          }
          Text(DownloadNotices.progressText(state))
            .font(.caption.monospacedDigit())
            .foregroundStyle(.secondary)
        }
        Button(intent: CancelDownloadIntent(downloadID: attributes.downloadID)) {
          Text("Cancel")
        }
        .buttonStyle(.bordered)
        .accessibilityLabel(attributes.isPrivate ? "Cancel Download" : "Cancel Download \(attributes.title)")
      }
    }
  }
}

private struct DownloadRing: View {
  let state: DownloadActivityAttributes.ContentState

  var body: some View {
    if state.phase == .running, let fraction = state.fraction {
      ProgressView(value: fraction)
        .progressViewStyle(.circular)
    } else {
      DownloadGlyph(phase: state.phase)
    }
  }
}

private struct DownloadGlyph: View {
  let phase: DownloadActivityAttributes.Phase

  var body: some View {
    switch phase {
    case .running: Image(systemName: "arrow.down.circle.fill").foregroundStyle(.tint)
    case .done: Image(systemName: "checkmark.circle.fill").foregroundStyle(.green)
    case .failed: Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(.orange)
    }
  }
}
