import Foundation

public struct LoginsState: Codable, Sendable, Equatable {
  public var activation: String
  public var connection: String
  public var serial: Int
  public var content: String
  public var digest: String
  public var indexKey: Data

  public init(activation: String, connection: String, serial: Int, content: String, digest: String, indexKey: Data) {
    self.activation = activation
    self.connection = connection
    self.serial = serial
    self.content = content
    self.digest = digest
    self.indexKey = indexKey
  }

  public var isWellFormed: Bool {
    UUID(uuidString: activation) != nil && LoginRecords.isConnection(connection) && LoginRecords.isRecordId(content)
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
  func deleteState() throws
  func denyState() throws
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

public enum RegularFile {
  public static func read(_ url: URL, limit: Int) -> Data? {
    guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path), attributes[.type] as? FileAttributeType == .typeRegular,
          let size = (attributes[.size] as? NSNumber)?.intValue, size <= limit,
          let handle = try? FileHandle(forReadingFrom: url)
    else { return nil }
    defer { try? handle.close() }
    guard let data = try? handle.read(upToCount: limit + 1), data.count <= limit else { return nil }
    return data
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

  var indexURL: URL { directory.appending(path: "index") }
  var offURL: URL { directory.appending(path: "off") }

  public func writeIndex(_ data: Data) throws {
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
      guard rename(temporary.path, indexURL.path) == 0 else { throw StoreFailure(-3) }
    } catch {
      try? manager.removeItem(at: temporary)
      throw error
    }
  }

  public func readIndex() -> Data? {
    RegularFile.read(indexURL, limit: LoginIndex.mostFileBytes)
  }

  public func removeIndex() {
    try? FileManager.default.removeItem(at: indexURL)
  }

  public var isOff: Bool { FileManager.default.fileExists(atPath: offURL.path) }

  public func setOff() throws {
    try FileManager.default.createDirectory(at: directory, withIntermediateDirectories: true)
    guard FileManager.default.createFile(atPath: offURL.path, contents: Data(), attributes: [.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication]) else { throw StoreFailure(-4) }
  }

  public func clearOff() throws {
    guard isOff else { return }
    try FileManager.default.removeItem(at: offURL)
  }
}
