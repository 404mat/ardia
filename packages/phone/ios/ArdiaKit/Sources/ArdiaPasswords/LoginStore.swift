import Foundation

public struct LoginsState: Codable, Sendable, Equatable {
  public var activation: String
  public var connection: String
  public var serial: Int
  public var publication: String
  public var digest: String
  public var indexKey: Data

  public init(activation: String, connection: String, serial: Int, publication: String, digest: String, indexKey: Data) {
    self.activation = activation
    self.connection = connection
    self.serial = serial
    self.publication = publication
    self.digest = digest
    self.indexKey = indexKey
  }

  public var isWellFormed: Bool {
    UUID(uuidString: activation) != nil && UUID(uuidString: publication) != nil && LoginRecords.isConnection(connection)
      && LoginRecords.isRecordId(digest) && indexKey.count == 32
  }
}

public struct KeyTag: Codable, Sendable, Equatable {
  public var activation: String
  public var connection: String

  public init(activation: String, connection: String) {
    self.activation = activation
    self.connection = connection
  }
}

public enum StoreRead<Value: Sendable>: Sendable {
  case missing
  case value(Value)
  case unavailable
  case malformed
}

public enum KeyRead {
  case key(Data, KeyTag)
  case missing
  case cancelled
  case refused
}

public protocol LoginStore: Sendable {
  func readState() -> StoreRead<LoginsState>
  func addState(_ state: LoginsState) throws
  func updateState(_ state: LoginsState) throws
  func addKey(_ key: inout Data, tag: KeyTag) throws
  func keyTag() -> StoreRead<KeyTag>
  func readKey(authenticatedWith context: AnyObject) -> KeyRead
  func deleteAll() throws
}

public struct StoreFailure: Error, Equatable {
  public let status: Int32

  public init(_ status: Int32) {
    self.status = status
  }
}

public struct LoginFiles: Sendable {
  public let directory: URL

  public init(directory: URL) {
    self.directory = directory
  }

  public static var shared: LoginFiles? {
    FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: AutoFillCounts.appGroup).map { LoginFiles(directory: $0.appending(path: "Logins", directoryHint: .isDirectory)) }
  }

  static let indexPrefix = "index-"
  static let offMarker = "off"

  func indexURL(_ publication: String) -> URL { directory.appending(path: Self.indexPrefix + publication) }

  public func writeIndex(_ data: Data, publication: String) throws {
    guard UUID(uuidString: publication) != nil else { throw StoreFailure(-1) }
    let manager = FileManager.default
    try manager.createDirectory(at: directory, withIntermediateDirectories: true)
    var folder = directory
    var values = URLResourceValues()
    values.isExcludedFromBackup = true
    try? folder.setResourceValues(values)
    let temporary = directory.appending(path: ".\(UUID().uuidString).tmp")
    guard manager.createFile(atPath: temporary.path, contents: nil, attributes: [.protectionKey: FileProtectionType.complete]) else { throw StoreFailure(-2) }
    do {
      let handle = try FileHandle(forWritingTo: temporary)
      try handle.write(contentsOf: data)
      try handle.synchronize()
      try handle.close()
      guard rename(temporary.path, indexURL(publication).path) == 0 else { throw StoreFailure(-3) }
    } catch {
      try? manager.removeItem(at: temporary)
      throw error
    }
  }

  public func readIndex(_ publication: String) -> Data? {
    guard UUID(uuidString: publication) != nil, let handle = try? FileHandle(forReadingFrom: indexURL(publication)) else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: LoginIndex.mostFileBytes + 1), data.count <= LoginIndex.mostFileBytes else { return nil }
    return data
  }

  public func removeIndexes(except kept: String? = nil) {
    let manager = FileManager.default
    for name in (try? manager.contentsOfDirectory(atPath: directory.path)) ?? [] where name != Self.offMarker {
      if let kept, name == Self.indexPrefix + kept { continue }
      try? manager.removeItem(at: directory.appending(path: name))
    }
  }

  public var isOff: Bool { FileManager.default.fileExists(atPath: directory.appending(path: Self.offMarker).path) }

  public func setOff() throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    guard FileManager.default.createFile(atPath: directory.appending(path: Self.offMarker).path, contents: Data(), attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]) else { throw StoreFailure(-4) }
  }

  public func clearOff() throws {
    let url = directory.appending(path: Self.offMarker)
    guard FileManager.default.fileExists(atPath: url.path) else { return }
    try FileManager.default.removeItem(at: url)
  }
}
