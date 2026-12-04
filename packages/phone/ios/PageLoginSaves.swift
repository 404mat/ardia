import ArdiaBrowser
import ArdiaPasswords
import UIKit
import WebKit

@MainActor
final class PageLoginSaves {
  static let shared = PageLoginSaves()
  static let keep: TimeInterval = 60

  private struct Pending {
    let submission: LoginSubmission
    let origin: String
    weak var webView: WKWebView?
    let document: Int
    let at: TimeInterval
    let sampledWindow: Int?
  }

  private final class Offer {
    let tabID: UUID
    let pageID: String
    let document: Int
    let origin: String
    let username: String
    let sampledWindow: Int?
    var alert: UIAlertController?
    var watcher: Task<Void, Never>?

    init(tabID: UUID, pageID: String, document: Int, origin: String, username: String, sampledWindow: Int?) {
      self.tabID = tabID
      self.pageID = pageID
      self.document = document
      self.origin = origin
      self.username = username
      self.sampledWindow = sampledWindow
    }
  }

  private let started = ContinuousClock.now
  private var pending: [UUID: Pending] = [:]
  private var budgets: [UUID: SaveOffer.Budget] = [:]
  private var documents: [UUID: (document: Int, url: String?)] = [:]
  private var expiries: [UUID: Task<Void, Never>] = [:]
  private var offering: Offer?
  private var observers: [NSObjectProtocol] = []

  private init() {
    observers.append(NotificationCenter.default.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { _ in
      MainActor.assumeIsolated { PageLoginSaves.shared.dropOffer() }
    })
    observers.append(NotificationCenter.default.addObserver(forName: UIApplication.didBecomeActiveNotification, object: nil, queue: .main) { _ in
      MainActor.assumeIsolated { PageLoginSaves.shared.dropExpired() }
    })
    observers.append(NotificationCenter.default.addObserver(forName: UIApplication.protectedDataWillBecomeUnavailableNotification, object: nil, queue: .main) { _ in
      MainActor.assumeIsolated { PageLoginSaves.shared.dropAll() }
    })
  }

  func start(_ engine: WebEngine) {
    PagePasswordFields.onReport = { webView, sender, body in PageLoginSaves.shared.heard(webView, sender: sender, body) }
    engine.onDocumentCommit = { tabID in PageLoginSaves.shared.committed(tabID) }
  }

  func forget(_ tabID: UUID) {
    drop(tabID)
    budgets[tabID] = nil
    documents[tabID] = nil
    if offering?.tabID == tabID { dropOffer() }
  }

  private func now() -> TimeInterval {
    let elapsed = (ContinuousClock.now - started).components
    return Double(elapsed.seconds) + Double(elapsed.attoseconds) / 1e18
  }

  private func heard(_ webView: WKWebView, sender: String, _ body: Any) {
    switch SubmissionReport.parse(body) {
    case .submitted(let submission)?:
      if !hold(submission, from: webView, sender: sender) { submission.wipe() }
    case .gone(let field)?:
      heardGone(field, from: webView, sender: sender)
    case nil:
      return
    }
  }

  private func watched(_ webView: WKWebView, sender: String) -> (page: WebTab, origin: String)? {
    guard let (pageID, page) = PhonePages.shared.page(showing: webView), let host = PageView.host(of: pageID), !page.isPrivate, !host.isPrivate,
          page.webView === webView, PhonePages.shared.engine.shownTabID == page.id, !page.isSyntheticDocument, page.failure == nil,
          let committed = documents[page.id], committed.document == page.committedDocuments, committed.document > 0,
          let origin = SaveOffer.watchedOrigin(isPrivate: page.isPrivate, committedURL: committed.url, loginsLive: PhoneLogins.shared.savesLogins,
                                               offersToSave: PhoneLogins.shared.offersToSave, neverSaved: PhoneLogins.shared.neverSaved()),
          RequestedOrigin.canonical(sender) == origin, budgets[page.id, default: SaveOffer.Budget()].charge(at: now())
    else { return nil }
    return (page, origin)
  }

  private func hold(_ submission: LoginSubmission, from webView: WKWebView, sender: String) -> Bool {
    guard let (page, origin) = watched(webView, sender: sender) else { return false }
    let tabID = page.id
    drop(tabID)
    let consent = UsageConsent.state()
    pending[tabID] = Pending(submission: submission, origin: origin, webView: webView, document: page.committedDocuments, at: now(), sampledWindow: consent.sharing ? consent.generation : nil)
    expiries[tabID] = Task {
      try? await Task.sleep(for: .seconds(Self.keep))
      guard !Task.isCancelled else { return }
      PageLoginSaves.shared.drop(tabID)
    }
    return true
  }

  private func heardGone(_ field: String, from webView: WKWebView, sender: String) {
    guard let (page, origin) = watched(webView, sender: sender), let entry = pending[page.id], entry.submission.field == field,
          entry.document == page.committedDocuments, entry.origin == origin
    else { return }
    offer(page.id)
  }

  private func committed(_ tabID: UUID) {
    if offering?.tabID == tabID { dropOffer() }
    guard let page = PhonePages.shared.engine.existingWebTab(tabID) else { return }
    documents[tabID] = (page.committedDocuments, page.webView?.url?.absoluteString)
    guard let entry = pending[tabID], page.committedDocuments > entry.document else { return }
    offer(tabID)
  }

  private func offer(_ tabID: UUID) {
    expiries.removeValue(forKey: tabID)?.cancel()
    guard let entry = pending.removeValue(forKey: tabID) else { return }
    guard offering == nil, now() - entry.at < Self.keep, let webView = entry.webView, let page = PhonePages.shared.engine.existingWebTab(tabID), page.webView === webView,
          let pageID = PhonePages.shared.pageID(of: tabID), PhoneLogins.shared.savesLogins, PhoneLogins.shared.offersToSave,
          !PhoneLogins.shared.neverSaved().contains(entry.origin)
    else { return entry.submission.wipe() }
    let offer = Offer(tabID: tabID, pageID: pageID, document: page.committedDocuments, origin: entry.origin, username: entry.submission.username, sampledWindow: entry.sampledWindow)
    guard presentable(offer) else { return entry.submission.wipe() }
    offering = offer
    Task {
      let sealed = await PhoneLogins.shared.seal(entry.submission, origin: offer.origin, username: offer.username)
      entry.submission.wipe()
      guard let sealed, offering === offer, presentable(offer) else { return finish(offer) }
      let rows = await PhoneLogins.shared.entries(origin: offer.origin)
      guard offering === offer, presentable(offer) else { return finish(offer) }
      let decision = SaveOffer.decide(rows, origin: offer.origin, username: offer.username, sealed: sealed)
      guard decision != .nothing else { return finish(offer) }
      present(offer, decision: decision, sealed: sealed)
    }
  }

  private func present(_ offer: Offer, decision: SaveOffer.Decision, sealed: String) {
    guard let root = PageView.host(of: offer.pageID)?.window?.rootViewController, root.presentedViewController == nil else { return finish(offer) }
    let updating = decision == .update
    let alert = UIAlertController(
      title: updating ? String(localized: "Update Password?") : String(localized: "Save Password?"),
      message: "\(offer.origin)\n\(offer.username.isEmpty ? String(localized: "No username") : offer.username)",
      preferredStyle: .alert
    )
    let accept = UIAlertAction(title: updating ? String(localized: "Update") : String(localized: "Save"), style: .default) { _ in
      MainActor.assumeIsolated { PageLoginSaves.shared.answered(offer) { await PageLoginSaves.shared.save(offer, sealed: sealed, updating: updating) } }
    }
    alert.addAction(accept)
    if !updating {
      alert.addAction(UIAlertAction(title: String(localized: "Never for This Site"), style: .default) { _ in
        MainActor.assumeIsolated { PageLoginSaves.shared.answered(offer) { await PageLoginSaves.shared.never(offer) } }
      })
    }
    alert.addAction(UIAlertAction(title: String(localized: "Not Now"), style: .cancel) { _ in
      MainActor.assumeIsolated { PageLoginSaves.shared.answered(offer) {} }
    })
    alert.preferredAction = accept
    offer.alert = alert
    root.present(alert, animated: true)
    PendingCounts.add(PendingCounts.passwordsSaveOffered, sampledWindow: offer.sampledWindow)
    offer.watcher = Task { [weak offer] in
      while !Task.isCancelled {
        try? await Task.sleep(for: .milliseconds(250))
        guard !Task.isCancelled, let offer, PageLoginSaves.shared.offering === offer else { return }
        if !PageLoginSaves.shared.presentable(offer) { return PageLoginSaves.shared.dropOffer() }
      }
    }
  }

  private func answered(_ offer: Offer, _ then: @escaping @MainActor () async -> Void) {
    guard offering === offer else { return }
    offer.alert = nil
    finish(offer)
    Task { await then() }
  }

  private func save(_ offer: Offer, sealed: String, updating: Bool) async {
    let saved = await PhoneLogins.shared.save(origin: offer.origin, username: offer.username, sealed: sealed, profileSyncId: nil)
    if saved {
      PendingCounts.add(updating ? PendingCounts.passwordsUpdated : PendingCounts.passwordsSaved, sampledWindow: offer.sampledWindow)
      return
    }
    PendingCounts.add(PendingCounts.passwordsSaveFailed, sampledWindow: offer.sampledWindow)
    guard let root = PageView.host(of: offer.pageID)?.window?.rootViewController, root.presentedViewController == nil,
          root.view.window?.windowScene?.activationState == .foregroundActive
    else { return }
    let failed = UIAlertController(title: String(localized: "Ardia couldn’t save this password."), message: nil, preferredStyle: .alert)
    failed.addAction(UIAlertAction(title: String(localized: "OK"), style: .default))
    root.present(failed, animated: true)
  }

  private func never(_ offer: Offer) async {
    await PhoneLogins.shared.neverSave(offer.origin)
    PendingCounts.add(PendingCounts.passwordsSaveNever, sampledWindow: offer.sampledWindow)
  }

  private func presentable(_ offer: Offer) -> Bool {
    guard let page = PhonePages.shared.page(offer.pageID), page.id == offer.tabID, !page.isPrivate, page.committedDocuments == offer.document,
          PhonePages.shared.engine.shownTabID == offer.tabID, let host = PageView.host(of: offer.pageID), host.page === page, !host.isPrivate,
          !host.parked, !host.isHidden, let scene = host.window?.windowScene, scene.activationState == .foregroundActive,
          UIApplication.shared.applicationState == .active, PhoneLogins.shared.savesLogins
    else { return false }
    return true
  }

  private func finish(_ offer: Offer) {
    guard offering === offer else { return }
    offering = nil
    offer.watcher?.cancel()
    offer.watcher = nil
    let shown = offer.alert
    offer.alert = nil
    if let shown, shown.presentingViewController != nil { shown.dismiss(animated: false) }
  }

  private func dropOffer() {
    if let offering { finish(offering) }
  }

  private func drop(_ tabID: UUID) {
    expiries.removeValue(forKey: tabID)?.cancel()
    pending.removeValue(forKey: tabID)?.submission.wipe()
  }

  private func dropExpired() {
    let time = now()
    for (tabID, entry) in pending where time - entry.at >= Self.keep { drop(tabID) }
  }

  private func dropAll() {
    for tabID in Array(pending.keys) { drop(tabID) }
    dropOffer()
  }
}
