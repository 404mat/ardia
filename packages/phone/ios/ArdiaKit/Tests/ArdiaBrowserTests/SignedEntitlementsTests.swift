import Foundation
import Testing

@testable import ArdiaBrowser

struct SignedEntitlementsTests {
  private static let granted = """
    <?xml version="1.0" encoding="UTF-8"?>
    <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
    <plist version="1.0"><dict>
    <key>com.apple.developer.web-browser</key><true/>
    <key>com.apple.developer.web-browser.public-key-credential</key><true/>
    </dict></plist>
    """

  private static func bigEndian(_ value: UInt32) -> [UInt8] {
    withUnsafeBytes(of: value.bigEndian, Array.init)
  }

  private static func superBlob(slots: [(type: UInt32, blob: [UInt8])], declaredLength: UInt32? = nil) -> [UInt8] {
    var offset = 12 + slots.count * 8
    var index: [UInt8] = []
    var blobs: [UInt8] = []
    for slot in slots {
      index += bigEndian(slot.type) + bigEndian(UInt32(offset))
      blobs += slot.blob
      offset += slot.blob.count
    }
    return bigEndian(SignedEntitlements.superBlobMagic) + bigEndian(declaredLength ?? UInt32(offset)) + bigEndian(UInt32(slots.count)) + index + blobs
  }

  private static func entitlementsBlob(_ xml: String) -> [UInt8] {
    let body = Array(xml.utf8)
    return bigEndian(SignedEntitlements.entitlementsBlobMagic) + bigEndian(UInt32(body.count + 8)) + body
  }

  private static func read(_ bytes: [UInt8]) -> [String: Any] {
    bytes.withUnsafeBytes { SignedEntitlements.entitlements(inCodeSignature: $0) }
  }

  @Test func findsThePasskeyGrantInTheEntitlementsSlotAfterTheCodeDirectory() {
    let codeDirectory = Self.bigEndian(0xfade_0c02) + Self.bigEndian(16) + [0, 0, 0, 0, 0, 0, 0, 0]
    let entitlements = Self.read(Self.superBlob(slots: [(0, codeDirectory), (5, Self.entitlementsBlob(Self.granted))]))
    #expect(SignedEntitlements.grants(SignedEntitlements.passkeyKey, in: entitlements))
    #expect(SignedEntitlements.grants("com.apple.developer.web-browser", in: entitlements))
  }

  @Test func aSignatureWithoutTheKeyOrWithoutAnEntitlementsSlotGrantsNothing() {
    let withoutKey = Self.granted.replacingOccurrences(of: "<key>com.apple.developer.web-browser.public-key-credential</key><true/>", with: "")
    #expect(!SignedEntitlements.grants(SignedEntitlements.passkeyKey, in: Self.read(Self.superBlob(slots: [(5, Self.entitlementsBlob(withoutKey))]))))
    #expect(Self.read(Self.superBlob(slots: [])).isEmpty)
  }

  @Test func aFalseOrNonBooleanValueIsNotAGrant() {
    let off = Self.granted.replacingOccurrences(of: "public-key-credential</key><true/>", with: "public-key-credential</key><false/>")
    let text = Self.granted.replacingOccurrences(of: "public-key-credential</key><true/>", with: "public-key-credential</key><string>YES</string>")
    for xml in [off, text] {
      #expect(!SignedEntitlements.grants(SignedEntitlements.passkeyKey, in: Self.read(Self.superBlob(slots: [(5, Self.entitlementsBlob(xml))]))))
    }
  }

  @Test func truncatedOrMalformedSignaturesReadAsEmptyWithoutReadingPastTheEnd() {
    let whole = Self.superBlob(slots: [(5, Self.entitlementsBlob(Self.granted))])
    for cut in [0, 3, 8, 12, 19, 24, whole.count - 1] {
      #expect(Self.read(Array(whole.prefix(cut))).isEmpty)
    }
    #expect(Self.read(Self.superBlob(slots: [(5, Self.entitlementsBlob(Self.granted))], declaredLength: 40)).isEmpty)
    var wrongMagic = whole
    wrongMagic[0] = 0
    #expect(Self.read(wrongMagic).isEmpty)
    let lyingLength = Self.bigEndian(SignedEntitlements.entitlementsBlobMagic) + Self.bigEndian(UInt32.max) + Array(Self.granted.utf8)
    #expect(Self.read(Self.superBlob(slots: [(5, lyingLength)])).isEmpty)
    let tooShort = Self.bigEndian(SignedEntitlements.entitlementsBlobMagic) + Self.bigEndian(4)
    #expect(Self.read(Self.superBlob(slots: [(5, tooShort)])).isEmpty)
    let manySlots = Self.bigEndian(SignedEntitlements.superBlobMagic) + Self.bigEndian(12) + Self.bigEndian(UInt32.max)
    #expect(Self.read(manySlots).isEmpty)
  }

  @Test func readingThisProcessNeverCrashesAndTheTestRunnerHoldsNoPasskeyGrant() {
    #expect(!SignedEntitlements.grants(SignedEntitlements.passkeyKey, in: SignedEntitlements.ofMainExecutable()))
  }
}
