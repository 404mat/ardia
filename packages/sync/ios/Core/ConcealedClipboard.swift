#if os(macOS)
import AppKit

public final class ConcealedClipboard {
  public static let concealedType = NSPasteboard.PasteboardType("org.nspasteboard.ConcealedType")
  public static let transientType = NSPasteboard.PasteboardType("org.nspasteboard.TransientType")
  public static let defaultLifetime: TimeInterval = 60

  private let pasteboard: NSPasteboard
  private let lifetime: TimeInterval
  private var written: Int?
  private var expiry: DispatchWorkItem?

  public init(pasteboard: NSPasteboard = .general, lifetime: TimeInterval = ConcealedClipboard.defaultLifetime) {
    self.pasteboard = pasteboard
    self.lifetime = lifetime
  }

  public var holdsOurCopy: Bool {
    dispatchPrecondition(condition: .onQueue(.main))
    return written != nil && written == pasteboard.changeCount
  }

  public func write(string: String) -> Bool {
    let item = NSPasteboardItem()
    guard item.setString(string, forType: .string) else { return false }
    return write(item)
  }

  public func write(fileURL url: URL) -> Bool {
    let item = NSPasteboardItem()
    guard url.isFileURL, item.setString(url.absoluteString, forType: .fileURL) else { return false }
    return write(item)
  }

  public func expireNow() {
    dispatchPrecondition(condition: .onQueue(.main))
    expiry?.cancel()
    expiry = nil
    guard let written else { return }
    self.written = nil
    Self.clear(pasteboard, ifStill: written)
  }

  private func write(_ item: NSPasteboardItem) -> Bool {
    dispatchPrecondition(condition: .onQueue(.main))
    guard item.setString("", forType: Self.concealedType), item.setString("", forType: Self.transientType) else { return false }
    expiry?.cancel()
    expiry = nil
    written = nil
    let prepared = pasteboard.prepareForNewContents(with: .currentHostOnly)
    guard pasteboard.writeObjects([item]) else {
      Self.clear(pasteboard, ifStill: prepared)
      return false
    }
    written = prepared
    let pasteboard = self.pasteboard
    let clear = DispatchWorkItem { [weak self] in
      Self.clear(pasteboard, ifStill: prepared)
      guard let self, self.written == prepared else { return }
      self.written = nil
      self.expiry = nil
    }
    expiry = clear
    DispatchQueue.main.asyncAfter(wallDeadline: .now() + lifetime, execute: clear)
    return true
  }

  private static func clear(_ pasteboard: NSPasteboard, ifStill count: Int) {
    if pasteboard.changeCount == count { pasteboard.clearContents() }
  }
}
#endif
