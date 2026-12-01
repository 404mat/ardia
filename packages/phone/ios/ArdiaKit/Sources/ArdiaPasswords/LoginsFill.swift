import Foundation

public struct LoginPick: Sendable, Equatable {
  public var activation: String
  public var publication: String
  public var id: String
  public var sealDigest: String
  public var origin: String
  public var username: String

  public init(activation: String, publication: String, id: String, sealDigest: String, origin: String, username: String) {
    self.activation = activation
    self.publication = publication
    self.id = id
    self.sealDigest = sealDigest
    self.origin = origin
    self.username = username
  }
}

public struct LoginShelf: Sendable, Equatable {
  public let state: LoginsState
  public let index: LoginIndex

  public func pick(_ entry: IndexEntry) -> LoginPick {
    LoginPick(activation: state.activation, publication: state.publication, id: entry.id, sealDigest: entry.sealDigest, origin: entry.origin, username: entry.username)
  }

  public func entry(id: String) -> IndexEntry? {
    index.entries.first { $0.id == id }
  }
}

public enum FillRefusal: String, Sendable, Equatable {
  case origin
  case key
  case cancelled
  case lockBusy
  case off
  case stale
  case open
  case claimed
}

public enum FillOutcome: Sendable, Equatable {
  case filled
  case refused(FillRefusal)
}

public enum LoginsFill {
  public static let lockWait = 2.0

  public static func shelf(store: any LoginStore, files: LoginFiles) -> LoginShelf? {
    for _ in 0..<2 {
      guard !files.isOff, case .value(let state) = store.readState() else { return nil }
      if let file = files.readIndex(state.publication), let index = LoginIndex.open(file, state: state) { return LoginShelf(state: state, index: index) }
    }
    return nil
  }

  public static func complete(_ pick: LoginPick, requestOrigin: String?, context: AnyObject, store: any LoginStore, files: LoginFiles, lock: VaultLock, lockWait: Double = lockWait, deliver: (String, String) -> Bool) -> FillOutcome {
    guard let requestOrigin, LoginOrigin.fillable(requestOrigin), pick.origin == requestOrigin else { return .refused(.origin) }
    var key: Data
    let tag: KeyTag
    switch store.readKey(authenticatedWith: context) {
    case .key(let data, let read):
      key = data
      tag = read
    case .cancelled: return .refused(.cancelled)
    case .missing, .refused: return .refused(.key)
    }
    defer { VaultSecrets.wipe(&key) }
    guard tag.activation == pick.activation else { return .refused(.stale) }
    let outcome = lock.held(within: lockWait) { () -> FillOutcome in
      guard let shelf = shelf(store: store, files: files) else { return .refused(.off) }
      guard shelf.state.activation == pick.activation, tag == KeyTag(activation: shelf.state.activation, connection: shelf.state.connection) else { return .refused(.stale) }
      guard let entry = shelf.entry(id: pick.id), entry.sealDigest == pick.sealDigest, entry.origin == pick.origin, entry.username == pick.username else { return .refused(.stale) }
      guard let password = try? SealedPassword.open(entry.sealed, origin: entry.origin, username: entry.username, key: key) else { return .refused(.open) }
      return deliver(entry.username, password) ? .filled : .refused(.claimed)
    }
    return outcome ?? .refused(.lockBusy)
  }
}
