import ArdiaPasswords
import AuthenticationServices
import LocalAuthentication
import UIKit

final class CredentialProviderViewController: ASCredentialProviderViewController {
  private let vault = KeychainLoginVault.fromBundle()
  private let counts = AutoFillCounts.shared
  private var finished = false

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
    fill(item, identity: (identity.recordIdentifier ?? "", identity.serviceIdentifier.identifier, identity.user), counting: .fillsSuggestion)
  }

  override func prepareCredentialList(for serviceIdentifiers: [ASCredentialServiceIdentifier]) {
    let requested = serviceIdentifiers.prefix(16).compactMap { RequestedSite.from(identifier: $0.identifier, isDomain: $0.type == .domain) }
    let list = LoginListController(vault: vault, requested: requested)
    list.onPick = { [weak self] item in
      self?.fill(item, identity: (item.id, item.origin, item.username), counting: .fillsList)
    }
    list.onCancel = { [weak self] in self?.end(.userCanceled) }
    let navigation = UINavigationController(rootViewController: list)
    addChild(navigation)
    navigation.view.frame = view.bounds
    navigation.view.autoresizingMask = [.flexibleWidth, .flexibleHeight]
    view.addSubview(navigation.view)
    navigation.didMove(toParent: self)
  }

  private func liveItem(for identity: ASPasswordCredentialIdentity) -> VaultItem? {
    guard let vault, let recordId = identity.recordIdentifier, LoginRecords.isRecordId(recordId),
          let manifest = try? vault.manifest(), manifest.enabled, let version = manifest.versions[recordId],
          let items = try? vault.items()
    else { return nil }
    return items.first { $0.id == recordId && $0.version == version && $0.origin == identity.serviceIdentifier.identifier && $0.username == identity.user && $0.isWellFormed }
  }

  private func fill(_ item: VaultItem, identity: (recordId: String, origin: String, username: String), counting field: AutoFillCounts.Field) {
    guard let vault else { return end(.failed) }
    let reason = "Fill your password for \(LoginOrigin.host(of: item.origin) ?? "this site")"
    Task {
      let outcome = await Task.detached { () -> Result<(VaultSecret, MirrorManifest?), VaultFailure> in
        let context = LAContext()
        context.localizedReason = reason
        do {
          try await context.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason)
        } catch let error as LAError where [.userCancel, .systemCancel, .appCancel, .userFallback].contains(error.code) {
          return .failure(.cancelled)
        } catch {
          return .failure(.refused(Int32(errSecAuthFailed)))
        }
        do {
          let secret = try vault.secret(for: item, context: context)
          return .success((secret, try? vault.manifest()))
        } catch let failure as VaultFailure {
          return .failure(failure)
        } catch {
          return .failure(.missing)
        }
      }.value
      switch outcome {
      case .success(let (secret, manifest)):
        guard CredentialCheck.handOver(identity: identity, item: item, secret: secret, manifest: manifest) else { return end(.credentialIdentityNotFound) }
        counts?.add(field)
        finished = true
        extensionContext.completeRequest(withSelectedCredential: ASPasswordCredential(user: item.username, password: secret.password), completionHandler: nil)
      case .failure(.cancelled):
        counts?.add(.authCancelled)
        end(.userCanceled)
      case .failure(.missing):
        end(.credentialIdentityNotFound)
      case .failure:
        end(.failed)
      }
    }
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

final class LoginListController: UITableViewController, UISearchResultsUpdating {
  var onPick: ((VaultItem) -> Void)?
  var onCancel: (() -> Void)?
  private let vault: KeychainLoginVault?
  private let requested: [RequestedSite]
  private var items: [VaultItem] = []
  private var manifest: MirrorManifest?
  private var rows: [PickerRow] = []
  private var picked = false

  init(vault: KeychainLoginVault?, requested: [RequestedSite]) {
    self.vault = vault
    self.requested = requested
    super.init(style: .insetGrouped)
  }

  required init?(coder: NSCoder) { nil }

  override func viewDidLoad() {
    super.viewDidLoad()
    title = "Passwords"
    navigationItem.leftBarButtonItem = UIBarButtonItem(systemItem: .cancel, primaryAction: UIAction { [weak self] _ in self?.onCancel?() })
    let search = UISearchController(searchResultsController: nil)
    search.searchResultsUpdater = self
    search.obscuresBackgroundDuringPresentation = false
    navigationItem.searchController = search
    navigationItem.hidesSearchBarWhenScrolling = false
    manifest = try? vault?.manifest()
    items = (try? vault?.items()) ?? []
    reload(search: "")
  }

  func updateSearchResults(for searchController: UISearchController) {
    reload(search: searchController.searchBar.text ?? "")
  }

  private func reload(search: String) {
    rows = LoginPicker.rows(items: items, manifest: manifest, requested: requested, search: search)
    tableView.reloadData()
  }

  private var matching: [PickerRow] { rows.filter(\.matchesRequest) }
  private var others: [PickerRow] { rows.filter { !$0.matchesRequest } }
  private func section(_ index: Int) -> [PickerRow] { matching.isEmpty || index == 1 ? others : matching }

  override func numberOfSections(in tableView: UITableView) -> Int { matching.isEmpty ? 1 : 2 }

  override func tableView(_ tableView: UITableView, titleForHeaderInSection section: Int) -> String? {
    if rows.isEmpty { return nil }
    return matching.isEmpty ? "All Passwords" : section == 0 ? "For This Website" : "Other Passwords"
  }

  override func tableView(_ tableView: UITableView, titleForFooterInSection section: Int) -> String? {
    rows.isEmpty && section == 0 ? "Passwords from your Mac appear here once AutoFill is on and sync has run in Ardia." : nil
  }

  override func tableView(_ tableView: UITableView, numberOfRowsInSection index: Int) -> Int { section(index).count }

  override func tableView(_ tableView: UITableView, cellForRowAt indexPath: IndexPath) -> UITableViewCell {
    let row = section(indexPath.section)[indexPath.row]
    let cell = UITableViewCell(style: .subtitle, reuseIdentifier: nil)
    var content = cell.defaultContentConfiguration()
    content.text = row.host
    content.secondaryText = "\(row.item.username.isEmpty ? "No username" : row.item.username) · \(row.item.profile)"
    content.secondaryTextProperties.color = .secondaryLabel
    cell.contentConfiguration = content
    cell.accessibilityLabel = "\(row.host), \(content.secondaryText ?? "")"
    return cell
  }

  override func tableView(_ tableView: UITableView, didSelectRowAt indexPath: IndexPath) {
    tableView.deselectRow(at: indexPath, animated: true)
    guard !picked else { return }
    picked = true
    onPick?(section(indexPath.section)[indexPath.row].item)
  }
}
