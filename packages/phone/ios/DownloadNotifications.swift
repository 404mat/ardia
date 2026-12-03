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

  private struct Running {
    let attributes: DownloadActivityAttributes
    let url: URL?
    var total: Int64?
    var step: Int64 = .min
    var updated = Date.distantPast
    var activity: Activity<DownloadActivityAttributes>?
  }

  private var running: [UUID: Running] = [:]
  private var privateNotices: Set<UUID> = []
  private var background: UIBackgroundTaskIdentifier = .invalid
  private var waitingOpen: NSObjectProtocol?

  public func adopt() {
    let center = UNUserNotificationCenter.current()
    center.delegate = self
    let retry = UNNotificationAction(identifier: Self.retryAction, title: "Retry", options: [.foreground])
    center.setNotificationCategories([
      UNNotificationCategory(identifier: Self.doneCategory, actions: [], intentIdentifiers: []),
      UNNotificationCategory(identifier: Self.failedCategory, actions: [], intentIdentifiers: []),
      UNNotificationCategory(identifier: Self.retryCategory, actions: [retry], intentIdentifiers: []),
    ])
    for activity in Activity<DownloadActivityAttributes>.activities {
      Task { await activity.end(nil, dismissalPolicy: .immediate) }
    }
  }

  static func askOnce() async -> Bool {
    let defaults = UserDefaults.standard
    guard await UNUserNotificationCenter.current().notificationSettings().authorizationStatus == .notDetermined, !defaults.bool(forKey: askedKey) else { return false }
    defaults.set(true, forKey: askedKey)
    return (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert])) ?? false
  }

  func started(_ start: DownloadStart, isPrivate: Bool) {
    let attributes = DownloadActivityAttributes(
      downloadID: start.id.uuidString,
      title: isPrivate ? DownloadNotices.privateTitle : DownloadNotices.name(start.fileName),
      site: isPrivate ? nil : DownloadNotices.host(start.url),
      isPrivate: isPrivate
    )
    var entry = Running(attributes: attributes, url: start.url, total: start.contentLength)
    for ended in Activity<DownloadActivityAttributes>.activities where ended.activityState == .ended { Self.end(ended) }
    if ActivityAuthorizationInfo().areActivitiesEnabled {
      let state = DownloadActivityAttributes.ContentState(bytes: 0, total: start.contentLength)
      entry.activity = try? Activity.request(attributes: attributes, content: ActivityContent(state: state, staleDate: nil))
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
      let state = DownloadActivityAttributes.ContentState(bytes: item.bytes, total: entry.total)
      Task { await activity.update(ActivityContent(state: state, staleDate: nil)) }
    }
  }

  func finished(_ outcome: DownloadOutcome, id: UUID) {
    let entry = running.removeValue(forKey: id)
    releaseBackgroundWhenIdle()
    guard let entry else { return }
    let isPrivate = entry.attributes.isPrivate
    let content = UNMutableNotificationContent()
    content.interruptionLevel = .passive
    content.threadIdentifier = "ardia.downloads"
    content.userInfo = ["download": id.uuidString, "private": isPrivate]
    let final: DownloadActivityAttributes.ContentState
    switch outcome {
    case .finished(let url):
      let size = (try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize).map(Int64.init) ?? entry.total
      content.title = isPrivate ? DownloadNotices.privateTitle : DownloadNotices.completeTitle
      content.body = isPrivate ? DownloadNotices.completeTitle : DownloadNotices.doneText(fileName: url.lastPathComponent, size: size)
      content.categoryIdentifier = Self.doneCategory
      content.userInfo["uri"] = url.absoluteString
      final = .init(bytes: size ?? 0, total: size, phase: .done, detail: DownloadNotices.completeTitle)
    case .failed(let fileName, let reason):
      let title = DownloadNotices.failedTitle(fileName)
      content.title = isPrivate ? DownloadNotices.privateTitle : title
      content.body = isPrivate ? DownloadNotices.failedTitle("") : DownloadNotices.failureWhy[reason] ?? ""
      content.categoryIdentifier = DownloadNotices.retries(reason, url: entry.url, isPrivate: isPrivate) ? Self.retryCategory : Self.failedCategory
      final = .init(bytes: 0, total: nil, phase: .failed, detail: isPrivate ? DownloadNotices.failedTitle("") : title)
    }
    if isPrivate { privateNotices.insert(id) }
    let request = UNNotificationRequest(identifier: Self.identifier(id.uuidString), content: content, trigger: nil)
    let activity = entry.activity
    Task {
      let posted = await Self.post(request)
      await activity?.end(ActivityContent(state: final, staleDate: nil), dismissalPolicy: posted ? .immediate : .default)
    }
  }

  func cancel(_ id: UUID) {
    let tracked = running.removeValue(forKey: id)
    PhonePages.shared.engine.downloads.cancel(id)
    let ending = tracked.map { [$0.activity].compactMap(\.self) } ?? Activity<DownloadActivityAttributes>.activities.filter { $0.attributes.downloadID == id.uuidString }
    ending.forEach { Self.end($0) }
    releaseBackgroundWhenIdle()
  }

  public func cancelFromActivity(_ downloadID: String) {
    guard let id = UUID(uuidString: downloadID) else { return }
    let isPrivate = running[id]?.attributes.isPrivate ?? true
    PhonePages.shared.downloadSink?(["name": "downloads.cancelled", "id": downloadID])
    cancel(id)
    if !isPrivate { PendingCounts.add(Self.cancels) }
  }

  func endPrivateSession() {
    for (id, entry) in running where entry.attributes.isPrivate {
      running[id] = nil
      Self.end(entry.activity)
    }
    UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: privateNotices.map { Self.identifier($0.uuidString) })
    privateNotices.removeAll()
    releaseBackgroundWhenIdle()
  }

  private func respond(action: String, downloadID: String, uri: String?, isPrivate: Bool) {
    if action == Self.retryAction {
      UNUserNotificationCenter.current().removeDeliveredNotifications(withIdentifiers: [Self.identifier(downloadID)])
      PhonePages.shared.downloadSink?(["name": "downloads.retryRequested", "id": downloadID])
      return
    }
    guard action == UNNotificationDefaultActionIdentifier, let uri, DownloadedFiles.file(uri) != nil else { return }
    if !isPrivate { PendingCounts.add(Self.opened) }
    openWhenShown(uri)
  }

  private func openWhenShown(_ uri: String) {
    if let waitingOpen { NotificationCenter.default.removeObserver(waitingOpen) }
    waitingOpen = nil
    if UIApplication.shared.applicationState == .active, PhonePages.hasKeyWindow {
      _ = DownloadedFiles.preview(uri)
      return
    }
    waitingOpen = NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { [weak self] _ in
      MainActor.assumeIsolated {
        guard let self else { return }
        if let waiting = self.waitingOpen { NotificationCenter.default.removeObserver(waiting) }
        self.waitingOpen = nil
        _ = DownloadedFiles.preview(uri)
      }
    }
  }

  private func holdBackground() {
    guard background == .invalid else { return }
    background = UIApplication.shared.beginBackgroundTask(withName: "Ardia downloads") { [weak self] in
      MainActor.assumeIsolated { self?.releaseBackground() }
    }
  }

  private func releaseBackgroundWhenIdle() {
    if running.isEmpty { releaseBackground() }
  }

  private func releaseBackground() {
    guard background != .invalid else { return }
    UIApplication.shared.endBackgroundTask(background)
    background = .invalid
  }

  private static func identifier(_ id: String) -> String { "ardia-download-\(id)" }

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
    let isPrivate = info["private"] as? Bool ?? true
    let action = response.actionIdentifier
    await MainActor.run { self.respond(action: action, downloadID: downloadID, uri: uri, isPrivate: isPrivate) }
  }
}
