import ArdiaPasswords
import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController {
  private let vault = KeychainLoginVault.fromBundle()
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
    guard let identity = credentialRequest.credentialIdentity as? ASPasswordCredentialIdentity, liveItem(for: identity) != nil else {
      return end(.credentialIdentityNotFound)
    }
    end(.userInteractionRequired)
  }

  override func prepareInterfaceToProvideCredential(for credentialRequest: any ASCredentialRequest) {
    showWaiting()
    guard let identity = credentialRequest.credentialIdentity as? ASPasswordCredentialIdentity, let item = liveItem(for: identity) else {
      return end(.credentialIdentityNotFound)
    }
    fill(item, requestOrigin: Self.origin(of: identity), username: identity.user, counting: .fillsSuggestion)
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
    let list = LoginListController(vault: vault, requestOrigin: requestOrigin)
    list.onPick = { [weak self] item in
      self?.fill(item, requestOrigin: requestOrigin, username: nil, counting: .fillsList)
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

  private func liveItem(for identity: ASPasswordCredentialIdentity) -> VaultItem? {
    guard let vault, let recordId = identity.recordIdentifier, LoginRecords.isRecordId(recordId), let origin = Self.origin(of: identity),
          let manifest = try? vault.manifest(), manifest.enabled, let version = manifest.versions[recordId],
          let item = try? vault.item(id: recordId, version: version)
    else { return nil }
    return item.origin == origin && item.username == identity.user && item.isWellFormed ? item : nil
  }

  private func fill(_ item: VaultItem, requestOrigin: String?, username: String?, counting field: AutoFillCounts.Field) {
    guard let vault, fillTask == nil, let attempt = gate.begin() else { return }
    let context = AuthContext()
    self.context = context
    let reason = "Fill your password for \(LoginOrigin.host(of: item.origin) ?? "this site")"
    fillTask = Task { [weak self] in
      let read = await Task.detached { () -> (authenticated: Bool, cancelled: Bool, secret: VaultSecret?) in
        do {
          guard try await context.context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) else { return (false, false, nil) }
        } catch let error as LAError where [.userCancel, .systemCancel, .appCancel, .userFallback].contains(error.code) {
          return (false, true, nil)
        } catch {
          return (false, false, nil)
        }
        return (true, false, try? vault.secret(for: item, authenticatedWith: context.context))
      }.value
      guard let self else { return }
      let manifest = (try? vault.manifest()) ?? nil
      let current = (try? vault.item(id: item.id, version: item.version)) ?? nil
      let outcome = self.gate.decide(attempt: attempt, authenticated: read.authenticated && !Task.isCancelled, requestOrigin: requestOrigin, recordId: item.id, username: username, item: current, secret: read.secret, manifest: manifest)
      switch outcome {
      case .fill:
        guard let secret = read.secret, !self.finished else { return }
        self.finished = true
        self.extensionContext.completeRequest(withSelectedCredential: ASPasswordCredential(user: item.username, password: secret.password), completionHandler: nil)
        let counts = self.counts
        Task.detached { counts?.add(field) }
      case .cancelled:
        return
      case .refused:
        if read.cancelled {
          let counts = self.counts
          self.end(.userCanceled)
          Task.detached { counts?.add(.authCancelled) }
        } else {
          self.end(.credentialIdentityNotFound)
        }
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
  var onPick: ((VaultItem) -> Void)?
  var onCancel: (() -> Void)?
  private let vault: KeychainLoginVault?
  private let requestOrigin: String?
  private var items: [VaultItem] = []
  private var manifest: MirrorManifest?
  private var rows: [PickerRow] = []
  private var picked = false

  init(vault: KeychainLoginVault?, requestOrigin: String?) {
    self.vault = vault
    self.requestOrigin = requestOrigin
    super.init(style: .insetGrouped)
  }

  required init?(coder: NSCoder) { nil }

  override func viewDidLoad() {
    super.viewDidLoad()
    title = "Passwords"
    navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.onCancel?() })
    manifest = try? vault?.manifest()
    if let requestOrigin { items = (try? vault?.items(origin: requestOrigin)) ?? [] }
    reload(search: "")
    if rows.count > 6 {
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
    rows = LoginPicker.rows(items: items, manifest: manifest, requestOrigin: requestOrigin, search: search)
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
    content.text = row.item.username.isEmpty ? "No username" : row.item.username
    content.secondaryText = "\(row.item.origin) · \(row.item.profile)"
    content.secondaryTextProperties.color = .secondaryLabel
    cell.contentConfiguration = content
    cell.accessibilityLabel = "\(content.text ?? ""), \(content.secondaryText ?? "")"
    return cell
  }

  override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    guard !picked else { return }
    picked = true
    onPick?(rows[indexPath.row].item)
  }
}
