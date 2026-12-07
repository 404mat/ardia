import ArdiaPasswords
import LocalAuthentication
import UIKit
import UniformTypeIdentifiers

@MainActor
enum PageSavedLoginsSheet {
  static func present() async {
    guard let session = PhoneLogins.shared.session(), let presenter = topViewController() else { return }
    let rows = await PhoneLogins.shared.allRows(for: session)
    guard PhoneLogins.shared.isCurrent(session), presenter.view.window != nil else { return }
    let list = SavedLoginsListController(rows: rows, session: session)
    let navigation = UINavigationController(rootViewController: list)
    navigation.modalPresentationStyle = .pageSheet
    if let sheet = navigation.sheetPresentationController {
      sheet.detents = [.large()]
      sheet.prefersGrabberVisible = true
    }
    presenter.present(navigation, animated: true)
  }

  private static func topViewController() -> UIViewController? {
    for scene in UIApplication.shared.connectedScenes {
      guard let windowScene = scene as? UIWindowScene, windowScene.activationState == .foregroundActive else { continue }
      let window = windowScene.windows.first(where: \.isKeyWindow) ?? windowScene.windows.first
      guard var top = window?.rootViewController else { continue }
      while let presented = top.presentedViewController, !presented.isBeingDismissed {
        top = presented
      }
      return top
    }
    return nil
  }
}

@MainActor
private final class SavedLoginsListController: UITableViewController, UISearchResultsUpdating {
  private var all: [PickerRow]
  private var rows: [PickerRow]
  private var session: PhoneLoginSession
  private var showsProfile: Bool
  private var observers: [NSObjectProtocol] = []

  init(rows: [PickerRow], session: PhoneLoginSession) {
    self.all = rows
    self.rows = rows
    self.session = session
    self.showsProfile = Set(rows.map(\.profile).filter { !$0.isEmpty }).count > 1
    super.init(style: .insetGrouped)
  }

  required init?(coder: NSCoder) { nil }

  deinit {
    let center = NotificationCenter.default
    for observer in observers { center.removeObserver(observer) }
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    title = String(localized: "Saved Passwords")
    tableView.accessibilityIdentifier = "savedPasswordsList"
    navigationItem.rightBarButtonItem = UIBarButtonItem(systemItem: .done, primaryAction: UIAction { [weak self] _ in
      self?.dismiss(animated: true)
    })
    let search = UISearchController(searchResultsController: nil)
    search.searchResultsUpdater = self
    search.obscuresBackgroundDuringPresentation = false
    search.searchBar.placeholder = String(localized: "Search passwords")
    navigationItem.searchController = search
    navigationItem.hidesSearchBarWhenScrolling = false
    definesPresentationContext = true

    for name in [PhoneLogins.changed, UIApplication.protectedDataWillBecomeUnavailableNotification] {
      observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.reloadFromStore() }
      })
    }
  }

  private func reloadFromStore() {
    guard let fresh = PhoneLogins.shared.session() else {
      dismiss(animated: true)
      return
    }
    session = fresh
    Task { @MainActor [weak self] in
      guard let self else { return }
      let loaded = await PhoneLogins.shared.allRows(for: fresh)
      guard PhoneLogins.shared.isCurrent(fresh) else { return }
      self.all = loaded
      self.showsProfile = Set(loaded.map(\.profile).filter { !$0.isEmpty }).count > 1
      self.rows = LoginPicker.matchingAll(loaded, search: self.navigationItem.searchController?.searchBar.text ?? "")
      self.tableView.reloadData()
    }
  }

  func updateSearchResults(for searchController: UISearchController) {
    rows = LoginPicker.matchingAll(all, search: searchController.searchBar.text ?? "")
    tableView.reloadData()
  }

  override func numberOfSections(in tableView: UITableView) -> Int { 1 }

  override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int { rows.count }

  override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
    if rows.isEmpty {
      return all.isEmpty ? String(localized: "No saved passwords yet.") : String(localized: "No matching passwords.")
    }
    return String(localized: "Passwords stay encrypted on this iPhone and fill only in Ardia’s tabs after Face ID or your passcode.")
  }

  override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
    let row = rows[indexPath.row]
    let cell = tableView.dequeueReusableCell(withIdentifier: "savedLogin") ?? UITableViewCell(style: .subtitle, reuseIdentifier: "savedLogin")
    var content = cell.defaultContentConfiguration()
    content.image = UIImage(systemName: "key.fill", withConfiguration: UIImage.SymbolConfiguration(textStyle: .subheadline, scale: .medium))
    content.imageProperties.tintColor = .tintColor
    content.text = LoginPicker.host(of: row.origin)
    let user = row.username.isEmpty ? String(localized: "No username") : row.username
    content.secondaryText = showsProfile && !row.profile.isEmpty ? "\(user) · \(row.profile)" : user
    content.secondaryTextProperties.color = .secondaryLabel
    cell.contentConfiguration = content
    cell.accessoryType = .disclosureIndicator
    return cell
  }

  override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    guard rows.indices.contains(indexPath.row) else { return }
    let detail = SavedLoginDetailController(row: rows[indexPath.row], session: session, showsProfile: showsProfile)
    navigationController?.pushViewController(detail, animated: true)
  }
}

@MainActor
private final class SavedLoginDetailController: UITableViewController {
  private let row: PickerRow
  private let session: PhoneLoginSession
  private let showsProfile: Bool
  private var revealedPassword: String?
  private var copiedField: String?
  private var authenticating = false
  private var observers: [NSObjectProtocol] = []

  init(row: PickerRow, session: PhoneLoginSession, showsProfile: Bool) {
    self.row = row
    self.session = session
    self.showsProfile = showsProfile
    super.init(style: .insetGrouped)
  }

  required init?(coder: NSCoder) { nil }

  deinit {
    let center = NotificationCenter.default
    for observer in observers { center.removeObserver(observer) }
  }

  override func viewDidLoad() {
    super.viewDidLoad()
    title = LoginPicker.host(of: row.origin)
    tableView.accessibilityIdentifier = "savedPasswordDetail"
    for name in [UIApplication.willResignActiveNotification, UIApplication.didEnterBackgroundNotification, UIApplication.protectedDataWillBecomeUnavailableNotification, PhoneLogins.changed] {
      observers.append(NotificationCenter.default.addObserver(forName: name, object: nil, queue: .main) { [weak self] _ in
        MainActor.assumeIsolated { self?.hidePassword() }
      })
    }
  }

  override func viewWillDisappear(_ animated: Bool) {
    super.viewWillDisappear(animated)
    hidePassword()
  }

  private func hidePassword() {
    guard revealedPassword != nil else { return }
    revealedPassword = nil
    tableView.reloadSections(IndexSet(integer: 1), with: .none)
  }

  override func numberOfSections(in tableView: UITableView) -> Int { 2 }

  override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
    section == 0 ? String(localized: "Account") : String(localized: "Password")
  }

  override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
    section == 1 ? String(localized: "Copied passwords stay on this iPhone and expire from the clipboard after 60 seconds.") : nil
  }

  override func tableView(_ tableView: UITableView, numberOfRowsInSection section: Int) -> Int {
    if section == 0 { return showsProfile && !row.profile.isEmpty ? 3 : 2 }
    return 3
  }

  override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
    let cell = UITableViewCell(style: .value1, reuseIdentifier: nil)
    var content = cell.defaultContentConfiguration()
    if indexPath.section == 0 {
      if indexPath.row == 0 {
        content.text = String(localized: "Website")
        content.secondaryText = copiedField == "origin" ? String(localized: "Copied") : row.origin
      } else if indexPath.row == 1 {
        content.text = String(localized: "Username")
        let display = row.username.isEmpty ? String(localized: "No username") : row.username
        content.secondaryText = copiedField == "username" ? String(localized: "Copied") : display
      } else {
        content.text = String(localized: "Profile")
        content.secondaryText = row.profile
        cell.selectionStyle = .none
      }
      content.secondaryTextProperties.color = copiedField == (indexPath.row == 0 ? "origin" : "username") ? .tintColor : .secondaryLabel
      cell.contentConfiguration = content
      return cell
    }
    if indexPath.row == 0 {
      content.text = String(localized: "Password")
      content.secondaryText = revealedPassword ?? "••••••••••••"
      if revealedPassword != nil {
        content.secondaryTextProperties.font = UIFont.monospacedSystemFont(ofSize: 15, weight: .regular)
        content.secondaryTextProperties.color = .label
      } else {
        content.secondaryTextProperties.color = .secondaryLabel
      }
      cell.selectionStyle = .none
    } else if indexPath.row == 1 {
      content.text = revealedPassword == nil ? String(localized: "Reveal Password") : String(localized: "Hide Password")
      content.textProperties.color = .tintColor
      content.image = UIImage(systemName: revealedPassword == nil ? "eye" : "eye.slash")
      content.imageProperties.tintColor = .tintColor
    } else {
      content.text = copiedField == "password" ? String(localized: "Password Copied") : String(localized: "Copy Password")
      content.textProperties.color = .tintColor
      content.image = UIImage(systemName: copiedField == "password" ? "checkmark" : "doc.on.doc")
      content.imageProperties.tintColor = .tintColor
    }
    cell.contentConfiguration = content
    return cell
  }

  override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    if indexPath.section == 0 {
      if indexPath.row == 0 {
        UIPasteboard.general.string = row.origin
        flashCopied("origin")
      } else if indexPath.row == 1, !row.username.isEmpty {
        UIPasteboard.general.string = row.username
        flashCopied("username")
      }
      return
    }
    if indexPath.row == 1 {
      if revealedPassword != nil {
        hidePassword()
      } else {
        unlock(copyOnly: false)
      }
    } else if indexPath.row == 2 {
      if let already = revealedPassword {
        copySecret(already)
      } else {
        unlock(copyOnly: true)
      }
    }
  }

  private func unlock(copyOnly: Bool) {
    guard !authenticating, PhoneLogins.shared.isCurrent(session) else { return }
    authenticating = true
    let host = LoginPicker.host(of: row.origin)
    let reason = copyOnly ? String(localized: "Copy password for \(host)") : String(localized: "View password for \(host)")
    Task { @MainActor [weak self] in
      guard let self else { return }
      defer { self.authenticating = false }
      let context = LAContext()
      defer { context.invalidate() }
      guard (try? await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)) == true else { return }
      guard PhoneLogins.shared.isCurrent(self.session) else { return }
      var secret: String?
      let outcome = PhoneLogins.shared.dispatch(self.row.pick, session: self.session, origin: self.row.origin, context: context) { _, password in
        secret = password
        return true
      }
      guard outcome == .filled, let secret else { return }
      if copyOnly {
        self.copySecret(secret)
      } else {
        self.revealedPassword = secret
        UIImpactFeedbackGenerator(style: .light).impactOccurred()
        self.tableView.reloadSections(IndexSet(integer: 1), with: .none)
      }
    }
  }

  private func copySecret(_ password: String) {
    UIPasteboard.general.setItems(
      [[UTType.utf8PlainText.identifier: password]],
      options: [.localOnly: true, .expirationDate: Date().addingTimeInterval(60)]
    )
    UIImpactFeedbackGenerator(style: .light).impactOccurred()
    flashCopied("password")
  }

  private func flashCopied(_ field: String) {
    copiedField = field
    tableView.reloadData()
    Task { @MainActor [weak self] in
      try? await Task.sleep(for: .seconds(1.5))
      guard let self, self.copiedField == field else { return }
      self.copiedField = nil
      self.tableView.reloadData()
    }
  }
}
