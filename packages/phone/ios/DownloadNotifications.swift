import ActivityKit
import ArdiaBrowser
import Foundation
import UIKit
import UserNotifications

@MainActor
public final class DownloadNotifications: NSObject {
  public static let shared = DownloadNotifications()

  static let doneCategory = "ardia.download.done"
  static let failedCategory = "ardia.download.failed"
  static let retryCategory = "ardia.download.failed.retry"
  static let retryAction = "ardia.download.retry"
  static let opened = "download_notifications_opened"
  static let cancels = "download_notification_cancels"
  private static let askedKey = "ardia.downloadNotifications.asked"
  private static let minimumGap: TimeInterval = 1
  private static let openTries = 12
  private static let openPause: Duration = .milliseconds(250)

  private struct Running {
    let attributes: DownloadActivityAttributes
    let url: URL?
    var total: Int64?
    var step: Int64 = .min
    var updated = Date.distantPast
    var activity: Activity<DownloadActivityAttributes>?
  }

  private var running: [UUID: Running] = [:]
  private var privateFiles: [String: URL] = [:]
  private var finishing = 0
  private var starts = 0
  private var privateSession = 0
  private var background: UIBackgroundTaskIdentifier = .invalid
  private var activeObserver: NSObjectProtocol?
  private var opening: Task<Void, Never>?

  public func adopt() {
    let center = UNUserNotificationCenter.current()
    center.delegate = self
    let retry = UNNotificationAction(identifier: Self.retryAction, title: "Retry", options: [.foreground])
    center.setNotificationCategories([
      UNNotificationCategory(identifier: Self.doneCategory, actions: [], intentIdentifiers: []),
      UNNotificationCategory(identifier: Self.failedCategory, actions: [], intentIdentifiers: []),
      UNNotificationCategory(identifier: Self.retryCategory, actions: [retry], intentIdentifiers: []),
    ])
    for activity in Activity<DownloadActivityAttributes>.activities { Self.end(activity) }
    let retryCategory = Self.retryCategory
    Self.removeDelivered { $0.content.userInfo["private"] as? Bool != false || $0.content.categoryIdentifier == retryCategory }
    activeObserver = NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated { self?.returned() }
    }
  }

  static func askOnce() async -> Bool {
    let defaults = UserDefaults.standard
    guard await UNUserNotificationCenter.current().notificationSettings().authorizationStatus == .notDetermined, !defaults.bool(forKey: askedKey) else { return false }
    defaults.set(true, forKey: askedKey)
    return (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert])) ?? false
  }

  func started(_ start: DownloadStart, isPrivate: Bool) {
    starts += 1
    let attributes = DownloadActivityAttributes(
      downloadID: start.id.uuidString,
      title: isPrivate ? DownloadNotices.privateTitle : DownloadNotices.name(start.fileName),
      site: isPrivate ? nil : DownloadNotices.host(start.url),
      isPrivate: isPrivate
    )
    var entry = Running(attributes: attributes, url: start.url, total: start.contentLength)
    for ended in Activity<DownloadActivityAttributes>.activities where ended.activityState == .ended { Self.end(ended) }
    if ActivityAuthorizationInfo().areActivitiesEnabled {
      entry.activity = try? Activity.request(attributes: attributes, content: ActivityContent(state: Self.state(bytes: 0, total: start.contentLength, isPrivate: isPrivate), staleDate: nil))
      entry.step = DownloadNotices.step(bytes: 0, total: start.contentLength)
    }
    running[start.id] = entry
    holdBackground()
  }

  func progressed(_ list: [DownloadProgressInfo]) {
    let now = Date()
    for item in list {
      guard var entry = running[item.id], let activity = entry.activity else { continue }
      if let total = item.total, total > 0 { entry.total = total }
      let step = DownloadNotices.step(bytes: item.bytes, total: entry.total)
      guard step != entry.step, now.timeIntervalSince(entry.updated) >= Self.minimumGap else { continue }
      entry.step = step
      entry.updated = now
      running[item.id] = entry
      let state = Self.state(bytes: item.bytes, total: entry.total, isPrivate: entry.attributes.isPrivate)
      Task { await activity.update(ActivityContent(state: state, staleDate: nil)) }
    }
  }

  func finished(_ outcome: DownloadOutcome, id: UUID) {
    guard let entry = running.removeValue(forKey: id) else {
      releaseBackgroundWhenIdle()
      return
    }
    let isPrivate = entry.attributes.isPrivate
    let content = UNMutableNotificationContent()
    content.interruptionLevel = .passive
    content.threadIdentifier = "ardia.downloads"
    content.userInfo = ["download": id.uuidString, "private": isPrivate]
    let final: DownloadActivityAttributes.ContentState
    switch outcome {
    case .finished(let url):
      let values = try? url.resourceValues(forKeys: [.fileSizeKey, .creationDateKey])
      let size = values?.fileSize.map(Int64.init) ?? entry.total
      content.title = isPrivate ? DownloadNotices.privateTitle : DownloadNotices.completeTitle
      content.body = isPrivate ? DownloadNotices.completeTitle : DownloadNotices.doneText(fileName: url.lastPathComponent, size: size)
      content.categoryIdentifier = Self.doneCategory
      if let created = values?.creationDate { content.userInfo["created"] = created.timeIntervalSince1970 }
      if isPrivate { privateFiles[id.uuidString] = url } else { content.userInfo["uri"] = url.absoluteString }
      final = .init(bytes: 0, total: nil, phase: .done, detail: DownloadNotices.completeTitle)
    case .failed(let fileName, let reason):
      let title = DownloadNotices.failedTitle(fileName)
      content.title = isPrivate ? DownloadNotices.privateTitle : title
      content.body = isPrivate ? DownloadNotices.failedTitle("") : DownloadNotices.failureWhy[reason] ?? ""
      content.categoryIdentifier = DownloadNotices.retries(reason, url: entry.url, isPrivate: isPrivate) ? Self.retryCategory : Self.failedCategory
      final = .init(bytes: 0, total: nil, phase: .failed, detail: isPrivate ? DownloadNotices.failedTitle("") : title)
    }
    let identifier = Self.identifier(id.uuidString)
    let request = UNNotificationRequest(identifier: identifier, content: content, trigger: nil)
    let activity = entry.activity
    let session = privateSession
    let startsThen = starts
    finishing += 1
    Task {
      let posted = await Self.post(request)
      let lingers = !posted && !isPrivate && startsThen == starts
      await activity?.end(ActivityContent(state: final, staleDate: nil), dismissalPolicy: lingers ? .default : .immediate)
      if isPrivate, session != privateSession { UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [identifier]) }
      if lingers, startsThen != starts { await activity?.end(nil, dismissalPolicy: .immediate) }
      finishing -= 1
      releaseBackgroundWhenIdle()
    }
  }

  func cancel(_ id: UUID) {
    let tracked = running.removeValue(forKey: id)
    PhonePages.shared.engine.downloads.cancel(id)
    let ending = tracked.map { [$0.activity].compactMap(\.self) } ?? Activity<DownloadActivityAttributes>.activities.filter { $0.attributes.downloadID == id.uuidString }
    finishing += 1
    Task {
      for activity in ending { await activity.end(nil, dismissalPolicy: .immediate) }
      finishing -= 1
      releaseBackgroundWhenIdle()
    }
  }

  public func cancelFromActivity(_ downloadID: String) {
    guard let id = UUID(uuidString: downloadID) else { return }
    let isPrivate = running[id]?.attributes.isPrivate ?? true
    PhonePages.shared.downloadSink?(["name": "downloads.cancelled", "id": downloadID])
    cancel(id)
    if !isPrivate { PendingCounts.add(Self.cancels) }
  }

  func endPrivateSession() {
    privateSession += 1
    privateFiles.removeAll()
    for (id, entry) in running where entry.attributes.isPrivate {
      running[id] = nil
      Self.end(entry.activity)
    }
    Self.removeDelivered { $0.content.userInfo["private"] as? Bool != false }
    releaseBackgroundWhenIdle()
  }

  private func returned() {
    guard !running.isEmpty else { return }
    holdBackground()
    for id in running.keys { running[id]?.step = .min }
  }

  private func respond(action: String, downloadID: String, uri: String?, created: Double?, isPrivate: Bool) {
    if action == Self.retryAction {
      UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [Self.identifier(downloadID)])
      PhonePages.shared.downloadSink?(["name": "downloads.retryRequested", "id": downloadID])
      return
    }
    guard action == UNNotificationDefaultActionIdentifier, let uri = uri ?? privateFiles[downloadID]?.absoluteString, let file = DownloadedFiles.file(uri) else { return }
    if let created, let now = (try? file.resourceValues(forKeys: [.creationDateKey]))?.creationDate, abs(now.timeIntervalSince1970 - created) > 1 { return }
    opening?.cancel()
    opening = Task {
      for _ in 0..<Self.openTries {
        if UIApplication.shared.applicationState == .active, PhonePages.hasKeyWindow, DownloadedFiles.preview(uri) {
          if !isPrivate { PendingCounts.add(Self.opened) }
          return
        }
        try? await Task.sleep(for: Self.openPause)
        if Task.isCancelled { return }
      }
    }
  }

  private func holdBackground() {
    guard background == .invalid else { return }
    background = UIApplication.shared.beginBackgroundTask(withName: "Ardia downloads") { [weak self] in
      MainActor.assumeIsolated { self?.backgroundExpired() }
    }
  }

  private func backgroundExpired() {
    let now = Date()
    for entry in running.values {
      guard let activity = entry.activity else { continue }
      let content = ActivityContent(state: activity.content.state, staleDate: now)
      Task { await activity.update(content) }
    }
    releaseBackground()
  }

  private func releaseBackgroundWhenIdle() {
    if running.isEmpty, finishing == 0 { releaseBackground() }
  }

  private func releaseBackground() {
    guard background != .invalid else { return }
    UIApplication.shared.endBackgroundTask(background)
    background = .invalid
  }

  private static func state(bytes: Int64, total: Int64?, isPrivate: Bool) -> DownloadActivityAttributes.ContentState {
    guard isPrivate else { return .init(bytes: bytes, total: total) }
    let step = DownloadNotices.step(bytes: bytes, total: total)
    return step < 0 ? .init(bytes: 0, total: nil) : .init(bytes: step, total: DownloadNotices.progressSteps)
  }

  private static func identifier(_ id: String) -> String { "ardia-download-\(id)" }

  private static func removeDelivered(where matches: @escaping @Sendable (UNNotificationRequest) -> Bool) {
    let center = UNUserNotificationCenter.current()
    center.getDeliveredNotifications { delivered in
      let ids = delivered.map(\.request).filter { $0.identifier.hasPrefix("ardia-download-") && matches($0) }.map(\.identifier)
      if !ids.isEmpty { center.removeDeliveredNotifications(withIdentifiers: ids) }
    }
  }

  private static func end(_ activity: Activity<DownloadActivityAttributes>?) {
    guard let activity else { return }
    Task { await activity.end(nil, dismissalPolicy: .immediate) }
  }

  private static func post(_ request: UNNotificationRequest) async -> Bool {
    let center = UNUserNotificationCenter.current()
    let status = await center.notificationSettings().authorizationStatus
    guard status == .authorized || status == .provisional else { return false }
    return (try? await center.add(request)) != nil
  }
}

extension DownloadNotifications: UNUserNotificationCenterDelegate {
  public nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification) async -> UNNotificationPresentationOptions {
    [.list]
  }

  public nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, didReceive response: UNNotificationResponse) async {
    let info = response.notification.request.content.userInfo
    guard let downloadID = info["download"] as? String else { return }
    let uri = info["uri"] as? String
    let created = info["created"] as? Double
    let isPrivate = info["private"] as? Bool ?? true
    let action = response.actionIdentifier
    await MainActor.run { self.respond(action: action, downloadID: downloadID, uri: uri, created: created, isPrivate: isPrivate) }
  }
}
