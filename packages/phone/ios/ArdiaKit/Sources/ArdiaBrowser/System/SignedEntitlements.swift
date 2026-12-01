import Foundation
import MachO

public enum SignedEntitlements {
  public static let passkeyKey = "com.apple.developer.web-browser.public-key-credential"

  public static let passkeysInPages: Bool = grants(passkeyKey, in: ofMainExecutable())

  static let superBlobMagic: UInt32 = 0xfade_0cc0
  static let entitlementsBlobMagic: UInt32 = 0xfade_7171
  static let entitlementsSlot: UInt32 = 5
  static let mostSlots = 64

  static func grants(_ key: String, in entitlements: [String: Any]) -> Bool {
    entitlements[key] as? Bool == true
  }

  static func ofMainExecutable() -> [String: Any] {
    guard let image = mainExecutable() else { return [:] }
    if let section = simulatorSection(image.header) { return plist(section) }
    guard let signature = codeSignature(image.header, slide: image.slide) else { return [:] }
    return entitlements(inCodeSignature: signature)
  }

  static func entitlements(inCodeSignature bytes: UnsafeRawBufferPointer) -> [String: Any] {
    func word(_ offset: Int) -> UInt32? {
      guard offset >= 0, offset <= bytes.count - 4 else { return nil }
      return UInt32(bigEndian: bytes.loadUnaligned(fromByteOffset: offset, as: UInt32.self))
    }
    guard word(0) == superBlobMagic, let declaredLength = word(4), let count = word(8) else { return [:] }
    let end = min(bytes.count, Int(declaredLength))
    for slot in 0..<min(Int(count), mostSlots) {
      guard let type = word(12 + slot * 8), let offset = word(16 + slot * 8) else { return [:] }
      let start = Int(offset)
      guard type == entitlementsSlot, word(start) == entitlementsBlobMagic, let length = word(start + 4) else { continue }
      let blobEnd = start + Int(length)
      guard Int(length) >= 8, blobEnd <= end else { return [:] }
      return plist(Data(bytes[(start + 8)..<blobEnd]))
    }
    return [:]
  }

  static func plist(_ data: Data) -> [String: Any] {
    (try? PropertyListSerialization.propertyList(from: data, format: nil)) as? [String: Any] ?? [:]
  }

  private static func mainExecutable() -> (header: UnsafePointer<mach_header_64>, slide: Int)? {
    for index in 0..<_dyld_image_count() {
      guard let header = _dyld_get_image_header(index), header.pointee.filetype == UInt32(MH_EXECUTE),
        header.pointee.magic == MH_MAGIC_64 else { continue }
      return (UnsafeRawPointer(header).assumingMemoryBound(to: mach_header_64.self), _dyld_get_image_vmaddr_slide(index))
    }
    return nil
  }

  private static func simulatorSection(_ header: UnsafePointer<mach_header_64>) -> Data? {
    var size: UInt = 0
    guard let start = getsectiondata(header, "__TEXT", "__entitlements", &size), size > 0 else { return nil }
    return Data(bytes: start, count: Int(size))
  }

  private static func codeSignature(_ header: UnsafePointer<mach_header_64>, slide: Int) -> UnsafeRawBufferPointer? {
    var cursor = UnsafeRawPointer(header).advanced(by: MemoryLayout<mach_header_64>.size)
    var linkEdit: segment_command_64?
    var signature: linkedit_data_command?
    for _ in 0..<header.pointee.ncmds {
      let command = cursor.loadUnaligned(as: load_command.self)
      if command.cmd == UInt32(LC_SEGMENT_64) {
        let segment = cursor.loadUnaligned(as: segment_command_64.self)
        if segmentName(segment) == "__LINKEDIT" { linkEdit = segment }
      } else if command.cmd == UInt32(LC_CODE_SIGNATURE) {
        signature = cursor.loadUnaligned(as: linkedit_data_command.self)
      }
      guard command.cmdsize >= UInt32(MemoryLayout<load_command>.size) else { return nil }
      cursor = cursor.advanced(by: Int(command.cmdsize))
    }
    guard let linkEdit, let signature else { return nil }
    let start = UInt64(signature.dataoff)
    guard start >= linkEdit.fileoff, start + UInt64(signature.datasize) <= linkEdit.fileoff + linkEdit.filesize,
      let base = UnsafeRawPointer(bitPattern: Int(linkEdit.vmaddr) + slide + Int(start - linkEdit.fileoff)) else { return nil }
    return UnsafeRawBufferPointer(start: base, count: Int(signature.datasize))
  }

  private static func segmentName(_ segment: segment_command_64) -> String {
    withUnsafeBytes(of: segment.segname) { String(decoding: $0.prefix { $0 != 0 }, as: UTF8.self) }
  }
}
