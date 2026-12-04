import Foundation

public final class LoginSubmission {
  public let field: String
  public let username: String
  private var password: Data

  init(field: String, username: String, password: Data) {
    self.field = field
    self.username = username
    self.password = password
  }

  deinit {
    VaultSecrets.wipe(&password)
  }

  public var isWiped: Bool { password.isEmpty }

  public func passwordText() -> String? {
    password.isEmpty ? nil : String(data: password, encoding: .utf8)
  }

  public func wipe() {
    VaultSecrets.wipe(&password)
  }
}

public enum SubmissionReport {
  case submitted(LoginSubmission)
  case gone(field: String)

  public static let longestPassword = 4096
  public static let longestUsername = 512

  public static func parse(_ body: Any?) -> SubmissionReport? {
    guard let fields = body as? [String: Any], let kind = fields["kind"] as? String, let field = fields["field"] as? String, isFieldToken(field) else { return nil }
    switch kind {
    case "gone":
      return fields.count == 2 ? .gone(field: field) : nil
    case "submit":
      guard fields.count == 4, let username = fields["username"] as? String, let password = fields["password"] as? String,
            !password.isEmpty, password.utf16.count <= longestPassword, password.utf8.count <= SealedPassword.longestPassword, isWellFormed(password),
            username.utf16.count <= longestUsername, LoginRecords.usernameFits(username), isWellFormed(username)
      else { return nil }
      return .submitted(LoginSubmission(field: field, username: username, password: Data(password.utf8)))
    default:
      return nil
    }
  }

  static func isFieldToken(_ text: String) -> Bool {
    text.utf8.count == 32 && text.utf8.allSatisfy { (0x30...0x39).contains($0) || (0x61...0x66).contains($0) }
  }

  static func isWellFormed(_ text: String) -> Bool {
    text.utf16.elementsEqual(String(decoding: Data(text.utf8), as: UTF8.self).utf16)
  }
}
