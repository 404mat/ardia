import ArdiaPasswords
import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController {
  private let store = KeychainLoginStore.fromBundle()
  private let files = LoginFiles.shared
  private let lock = VaultLock.shared
  private let counts = AutoFillCounts.shared
  private let gate = FillGate()
  private var context: AuthContext?
  private var fillTask: Task<Void, Never>?
  private var finished = false

  private static let isTestBuild: Bool = {
    let app = Bundle.main.bundleURL.deletingLastPathComponent().deletingLastPathComponent()
    return (Bundle(url: app)?.object(forInfoDictionaryKey: "ArdiaTestBuild") as? String)?.uppercased() == "YES"
  }()

  override func provideCredentialWithoutUserInteraction(for credentialRequest: any ASCredentialRequest) {
    guard let identity = credentialRequest.credentialIdentity as? ASPasswordCredentialIdentity, pick(for: identity) != nil else {
      return end(.credentialIdentityNotFound)
    }
    end(.userInteractionRequired)
  }

  override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
    showWaiting()
    guard let identity = credentialRequest.credentialIdentity as? ASPasswordCredentialIdentity, let pick = pick(for: identity) else {
      return end(.credentialIdentityNotFound)
    }
    fill(pick, requestOrigin: Self.origin(of: identity), counting: .fillsSuggestion)
  }

  override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
    let requests = serviceIdentifiers.prefix(RequestedOrigin.mostIdentifiers + 1).map { RequestIdentifier(identifier: $0.identifier, isURL: $0.type == .URL) }
    let requestOrigin = RequestedOrigin.of(Array(requests))
    if Self.isTestBuild {
      let kinds = requests.map { request -> String in
        let parts = URLComponents(string: request.identifier)
        return "\(request.isURL ? "url" : "domain") scheme=\(parts?.scheme ?? "none") port=\(parts?.port.map { _ in "yes" } ?? "no") path=\((parts?.path).map { $0.isEmpty || $0 == "/" ? "no" : "yes" } ?? "no")"
      }
      NSLog("PAGELAB autofill request count=%d %@ exact=%@", requests.count, kinds.joined(separator: " | "), requestOrigin == nil ? "no" : "yes")
    }
    let shelf = store.flatMap { store in files.flatMap { LoginsFill.shelf(store: store, files: $0) } }
    let list = LoginListController(shelf: shelf, requestOrigin: requestOrigin)
    list.onPick = { [weak self] pick in
      self?.fill(pick, requestOrigin: requestOrigin, counting: .fillsList)
    }
    list.onCancel = { [weak self] in self?.cancelFill() }
    let navigation = UINavigationController(rootViewController: list)
    addChild(navigation)
    navigation.view.frame = view.bounds
    navigation.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(navigation.view)
    navigation.didMove(toParent: self)
  }

  override func viewWillDisappear(_ animated: Bool) {
    super.viewWillDisappear(animated)
    if !finished { cancelFill() }
  }

  private static func origin(of identity: ASPasswordCredentialIdentity) -> String? {
    identity.serviceIdentifier.type == .URL ? RequestedOrigin.canonical(identity.serviceIdentifier.identifier) : nil
  }

  private func pick(for identity: ASPasswordCredentialIdentity) -> LoginPick? {
    guard let store, let files, let recordId = identity.recordIdentifier, LoginRecords.isRecordId(recordId), let origin = Self.origin(of: identity),
          let shelf = LoginsFill.shelf(store: store, files: files), let entry = shelf.entry(id: recordId), entry.origin == origin, entry.username == identity.user
    else { return nil }
    return shelf.pick(entry)
  }

  private func fill(_ pick: LoginPick, requestOrigin: String?, counting field: AutoFillCounts.Field) {
    guard fillTask == nil, !finished else { return }
    guard let store, let files, let lock, let attempt = gate.begin() else { return end(.credentialIdentityNotFound) }
    let context = AuthContext()
    self.context = context
    let windowAtStart = counts?.window()
    let reason = "Fill your password for \(LoginOrigin.host(of: pick.origin) ?? "this site")"
    fillTask = Task { [weak self] in
      let auth = await Task.detached { () -> (authenticated: Bool, cancelled: Bool) in
        do {
          return (try await context.context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason), false)
        } catch let error as LAError where [.userCancel, .systemCancel, .appCancel, .userFallback].contains(error.code) {
          return (false, true)
        } catch {
          return (false, false)
        }
      }.value
      guard let self, !self.gate.isEnded, !Task.isCancelled else { return }
      let counts = self.counts
      guard auth.authenticated else {
        if auth.cancelled {
          self.end(.userCanceled)
          Task.detached { counts?.add(.authCancelled, window: windowAtStart) }
        } else {
          self.end(.credentialIdentityNotFound)
        }
        return
      }
      var windowAtHandoff: Int?
      let outcome = LoginsFill.complete(pick, requestOrigin: requestOrigin, context: context.context, store: store, files: files, lock: lock) { user, password in
        guard self.gate.claim(attempt), !self.finished else { return false }
        self.finished = true
        windowAtHandoff = counts?.window()
        self.extensionContext.completeRequest(withSelectedCredential: ASPasswordCredential(user: user, password: password), completionHandler: nil)
        return true
      }
      let window = windowAtHandoff
      switch outcome {
      case .filled:
        Task.detached { counts?.add(field, window: window) }
      case .refused(.cancelled):
        self.end(.userCanceled)
        Task.detached { counts?.add(.authCancelled, window: windowAtStart) }
      case .refused(.claimed):
        return
      case .refused(.open):
        self.end(.credentialIdentityNotFound)
        Task.detached { counts?.add(.openFailed, window: windowAtStart) }
      case .refused:
        self.end(.credentialIdentityNotFound)
      }
    }
  }

  private func cancelFill() {
    gate.cancel()
    context?.context.invalidate()
    fillTask?.cancel()
    end(.userCanceled)
  }

  private func end(_ code: ASExtensionError.Code) {
    guard !finished else { return }
    finished = true
    extensionContext.cancelRequest(withError: ASExtensionError(code))
  }

  private func showWaiting() {
    let spinner = UIActivityIndicatorView(style: .medium)
    spinner.translatesAutoresizingMaskIntoConstraints = false
    spinner.startAnimating()
    view.backgroundColor = .systemBackground
    view.addSubview(spinner)
    NSLayoutConstraint.activate([spinner.centerXAnchor.constraint(equalTo: view.centerXAnchor), spinner.centerYAnchor.constraint(equalTo: view.centerYAnchor)])
  }
}

nonisolated final class AuthContext: @unchecked Sendable {
  let context = LAContext()
}

final class LoginListController: UITableViewController, UISearchResultsUpdating {
  var onPick: ((LoginPick) -> Void)?
  var onCancel: (() -> Void)?
  private let shelf: LoginShelf?
  private let requestOrigin: String?
  private var all: [PickerRow] = []
  private var rows: [PickerRow] = []
  private var picked = false

  init(shelf: LoginShelf?, requestOrigin: String?) {
    self.shelf = shelf
    self.requestOrigin = requestOrigin
    super.init(style: .insetGrouped)
  }

  required init?(coder: NSCoder) { nil }

  override func viewDidLoad() {
    super.viewDidLoad()
    title = "Passwords"
    navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.onCancel?() })
    if let shelf {
      all = LoginPicker.rows(entries: shelf.index.entries, requestOrigin: requestOrigin, search: "")
    }
    reload(search: "")
    if all.count > 6 {
      let search = UISearchController(searchResultsController: nil)
      search.searchResultsUpdater = self
      search.obscuresBackgroundDuringPresentation = false
      navigationItem.searchController = search
      navigationItem.hidesSearchBarWhenScrolling = false
    }
  }

  func updateSearchResults(for searchController: UISearchController) {
    reload(search: searchController.searchBar.text ?? "")
  }

  private func reload(search: String) {
    rows = LoginPicker.matching(all, search: search)
    tableView.reloadData()
  }

  override func numberOfSections(in tableView: UITableView) -> Int { 1 }

  override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
    rows.isEmpty ? nil : requestOrigin
  }

  override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
    rows.isEmpty ? "No passwords from your desktop for this site." : nil
  }

  override func tableView(_ tableView: UITableView, numberOfRowsInSection index: Int) -> Int { rows.count }

  override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
    let row = rows[indexPath.row]
    let cell = UITableViewCell(style: .subtitle, reuseIdentifier: nil)
    var content = cell.defaultContentConfiguration()
    content.text = row.entry.username.isEmpty ? "No username" : row.entry.username
    content.secondaryText = "\(row.entry.origin) · \(row.entry.profile)"
    content.secondaryTextProperties.color = .secondaryLabel
    cell.contentConfiguration = content
    cell.accessibilityLabel = "\(content.text ?? ""), \(content.secondaryText ?? "")"
    return cell
  }

  override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    guard !picked else { return }
    picked = true
    guard let shelf else { return }
    onPick?(shelf.pick(rows[indexPath.row].entry))
  }
}
