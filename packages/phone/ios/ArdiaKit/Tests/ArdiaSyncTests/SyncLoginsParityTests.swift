import ArdiaPasswords
import ArdiaShared
import ArdiaSyncCore
import Foundation
import JavaScriptCore
import Testing
@testable import ArdiaSync

@MainActor
@Suite struct SyncLoginsParityTests: SyncLoginsFixture {
  struct ReadCases: Decodable {
    struct Case: Decodable {
      var name: String
      var origin: String
      var username: String
      var sealed: String
      var outcomes: [String: [String: String]?]
    }

    var entropy: String
    var cases: [Case]
  }

  @Test func round4_theOpenerAndTheAppsKeyReadTheSharedPasswordVectorsAsTheSwiftReferenceDid() throws {
    let table = try JSONDecoder().decode(ReadCases.self, from: Data(contentsOf: Self.repoRoot.appending(path: "packages/core-rs/tests/password-read-cases.json")))
    let inputs = try JSONSerialization.jsonObject(with: Data(contentsOf: Self.repoRoot.appending(path: "packages/sync/tests/fixtures/sync-vectors/inputs.json"))) as? [String: Any] ?? [:]
    let hex = try #require((inputs["entropies"] as? [String: String])?[table.entropy])
    let entropy = Data(stride(from: 0, to: hex.count, by: 2).map { UInt8(hex[hex.index(hex.startIndex, offsetBy: $0)...].prefix(2), radix: 16)! })
    let key = try #require(PasswordKey.derive(entropy: entropy))
    #expect(table.cases.count >= 14)
    let scalars: ([String: String]) -> [String: [UInt32]] = { $0.mapValues { $0.unicodeScalars.map(\.value) } }
    for item in table.cases {
      let expected = try #require(item.outcomes["swift"] ?? nil, "\(item.name)")
      let got: [String: String]
      do {
        got = ["password": try SealedPassword.open(item.sealed, origin: item.origin, username: item.username, key: key)]
      } catch SealedPassword.Failure.authentication {
        got = ["error": "authentication"]
      } catch {
        got = ["error": "format"]
      }
      if expected["password"] == "" {
        #expect(got == ["error": "format"], "\(item.name): the phone never fills an empty password")
      } else {
        #expect(scalars(got) == scalars(expected), "\(item.name)")
      }
    }
  }

  @Test func round6_blocker4_theNativeChargeAndNumbersMatchTheShippedCompanion() throws {
    let script = try ScriptEngine(scripts: [.sync])
    let encode: (String) -> String = { String(decoding: (try? JSONEncoder().encode($0)) ?? Data(), as: UTF8.self) }
    var samples = ["", "plain", "é😀a", "\"\\/", "\u{0}\u{1F}\n\t", "\u{2028}\u{2029}", String(repeating: "\"", count: 300), "https://shop.example:8443", "QUJD/+=="]
    samples += HostileStrings.all
    var disagreements: [String] = []
    for sample in samples {
      let bundle = try script.call(.sync, "escapedBytes", json: [encode(sample)])
      if Int(bundle) != LoginRecords.escapedBytes(sample) { disagreements.append("\(sample.debugDescription): bundle \(bundle), native \(LoginRecords.escapedBytes(sample))") }
      let written = try JSONEncoder().encode(sample).count - 2
      if written > LoginRecords.escapedBytes(sample) { disagreements.append("\(sample.debugDescription) writes \(written) bytes") }
    }
    #expect(disagreements == [])
    let source = try String(contentsOf: Self.repoRoot.appending(path: "packages/sync/src/companion/logins.ts"), encoding: .utf8)
    let context = JSContext()!
    for line in source.split(separator: "\n") where line.hasPrefix("export const ") && !line.contains("=>") {
      context.evaluateScript(String(line.dropFirst("export ".count)).replacingOccurrences(of: "const ", with: "var "))
    }
    let shared: [String: Int] = [
      "LONGEST_SEALED": LoginRecords.longestSealed, "LONGEST_USERNAME": LoginRecords.longestUsername, "LONGEST_PROFILE_ESCAPED_BYTES": LoginRecords.longestProfileEscapedBytes,
      "MOST_LOGINS": LoginRecords.mostLogins, "MOST_LOGIN_BYTES": LoginRecords.mostLoginBytes, "ROW_OVERHEAD": LoginRecords.rowOverhead,
      "INDEX_HEADER_BYTES": LoginRecords.indexHeaderBytes, "MOST_INDEX_BYTES": LoginIndex.mostFileBytes,
    ]
    for (name, native) in shared {
      #expect(context.evaluateScript(name)?.toInt32() == Int32(native), "\(name)")
    }
  }

  @Test func theNativeOriginRuleMatchesTheShippedCompanionBundle() throws {
    let script = try ScriptEngine(scripts: [.sync])
    let encode: (String) -> String = { String(decoding: (try? JSONEncoder().encode($0)) ?? Data(), as: UTF8.self) }
    var candidates = ["https://shop.example", "https://shop.example:8443", "https://shop.example.", "https://192.168.1.10", "https://localhost", "https://Shop.example", "https://127.1", "https://shop.example:443", "http://shop.example", "https://shop.0xg", "https://a.0x1f", "https://a.0x", "https://xn--bcher-kva.example", "https://my_host.example", "https://b\u{fc}cher.example", "https://0x7f.0.0.1", "https://2130706433"]
    for hostile in HostileStrings.all {
      candidates += [hostile, "https://\(hostile)", "https://shop.example\(hostile)", "https://\(hostile).example", "https://shop.example:\(hostile)"]
    }
    var disagreements: [String] = []
    for candidate in candidates {
      let bundle = try script.call(.sync, "fillableOrigin", json: [encode(candidate)]) == "true"
      if bundle != LoginOrigin.fillable(candidate) { disagreements.append(candidate.debugDescription) }
    }
    #expect(disagreements == [])
    #expect(candidates.count > 400)
  }
}
