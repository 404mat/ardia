import AppKit
import ArdiaCore

enum FileDropRefusal {
  static let noPage = "no_page"

  private static let promiseTypes = Set(NSFilePromiseReceiver.readableDraggedTypes)
  private static let imageTypes = Set(NSImage.imageTypes)

  static func holdsFiles(_ pasteboard: NSPasteboard) -> Bool {
    (pasteboard.types ?? []).contains { $0 == .fileURL || promiseTypes.contains($0.rawValue) || imageTypes.contains($0.rawValue) }
  }

  static func pageUnder(_ point: NSPoint, in window: NSWindow?) -> ArdiaWebView? {
    var found: [ArdiaWebView] = []
    func walk(_ view: NSView) {
      if let page = view as? ArdiaWebView {
        if !page.isHiddenOrHasHiddenAncestor, page.convert(page.bounds, to: nil).contains(point) { found.append(page) }
        return
      }
      for sub in view.subviews { walk(sub) }
    }
    if let root = window?.contentView { walk(root) }
    return found.last(where: { $0.visible }) ?? found.last
  }

  final class Tracker {
    private weak var last: ArdiaWebView?
    private var sampled = false

    func next(at point: NSPoint, in window: NSWindow?) -> String? {
      let under = FileDropRefusal.pageUnder(point, in: window)
      guard sampled else {
        sampled = true
        last = under
        return under?.dropRefusalPage ?? FileDropRefusal.noPage
      }
      guard let under, under !== last else { return nil }
      last = under
      return under.dropRefusalPage
    }
  }
}
