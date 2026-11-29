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
    clearIfStillOurs()
  }

  private func write(_ item: NSPasteboardItem) -> Bool {
    dispatchPrecondition(condition: .onQueue(.main))
    guard item.setString("", forType: Self.concealedType), item.setString("", forType: Self.transientType) else { return false }
    expiry?.cancel()
    expiry = nil
    written = nil
    pasteboard.prepareForNewContents(with: .currentHostOnly)
    guard pasteboard.writeObjects([item]) else {
      pasteboard.clearContents()
      return false
    }
    written = pasteboard.changeCount
    let clear = DispatchWorkItem { [weak self] in self?.clearIfStillOurs() }
    expiry = clear
    DispatchQueue.main.asyncAfter(deadline: .now() + lifetime, execute: clear)
    return true
  }

  private func clearIfStillOurs() {
    guard let written else { return }
    self.written = nil
    expiry = nil
    if pasteboard.changeCount == written { pasteboard.clearContents() }
  }
}
#endif
