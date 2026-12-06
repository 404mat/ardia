import CoreGraphics
import Foundation

public enum KeyboardVisibilityRules {
  public static func isVisible(endFrameInWindow: CGRect, windowBounds: CGRect) -> Bool {
    guard !endFrameInWindow.isNull, !endFrameInWindow.isEmpty, !windowBounds.isEmpty else { return false }
    let overlap = endFrameInWindow.intersection(windowBounds)
    return !overlap.isNull && overlap.height > 1
  }
}

#if canImport(UIKit)
import UIKit
import WebKit

@MainActor
public final class PageEditingState {
  public static let shared = PageEditingState()

  public private(set) var isKeyboardVisible = false

  private init() {
    let center = NotificationCenter.default
    center.addObserver(self, selector: #selector(keyboardWillChange(_:)), name: UIResponder.keyboardWillShowNotification, object: nil)
    center.addObserver(self, selector: #selector(keyboardWillChange(_:)), name: UIResponder.keyboardDidShowNotification, object: nil)
    center.addObserver(self, selector: #selector(keyboardWillChange(_:)), name: UIResponder.keyboardWillChangeFrameNotification, object: nil)
    center.addObserver(self, selector: #selector(keyboardWillHide(_:)), name: UIResponder.keyboardWillHideNotification, object: nil)
    center.addObserver(self, selector: #selector(keyboardWillHide(_:)), name: UIResponder.keyboardDidHideNotification, object: nil)
  }

  @objc private func keyboardWillChange(_ note: Notification) {
    updateKeyboardVisibility(from: note)
  }

  public func updateKeyboardVisibility(from note: Notification) {
    guard let screenFrame = (note.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? NSValue)?.cgRectValue else {
      isKeyboardVisible = true
      return
    }
    if let window = Self.activeWindow {
      let inWindow = window.convert(screenFrame, from: nil)
      isKeyboardVisible = KeyboardVisibilityRules.isVisible(endFrameInWindow: inWindow, windowBounds: window.bounds)
    } else {
      isKeyboardVisible = screenFrame.height > 1
    }
  }

  @objc private func keyboardWillHide(_ note: Notification) {
    isKeyboardVisible = false
  }

  public func noteKeyboardHidden() {
    isKeyboardVisible = false
  }

  private static var activeWindow: UIWindow? {
    for scene in UIApplication.shared.connectedScenes {
      guard let windowScene = scene as? UIWindowScene else { continue }
      if let keyWindow = windowScene.windows.first(where: \.isKeyWindow) { return keyWindow }
      if let first = windowScene.windows.first { return first }
    }
    return nil
  }

  public func isEditing(_ webView: WKWebView) -> Bool {
    guard isKeyboardVisible else { return false }
    return Self.containsFirstResponder(webView)
  }

  public static func isScrollActive(_ webView: WKWebView) -> Bool {
    hasActiveScrollView(in: webView)
  }

  public static func isChildScrollActive(_ webView: WKWebView) -> Bool {
    hasActiveScrollView(in: webView, skipping: webView.scrollView)
  }

  public static func scrollOffsetSignature(of webView: WKWebView) -> Int {
    var hasher = Hasher()
    hashScrollOffsets(in: webView, into: &hasher)
    return hasher.finalize()
  }

  private static func hashScrollOffsets(in view: UIView, into hasher: inout Hasher) {
    if let scroller = view as? UIScrollView {
      hasher.combine(ObjectIdentifier(scroller))
      hasher.combine(scroller.contentOffset.x)
      hasher.combine(scroller.contentOffset.y)
    }
    for subview in view.subviews {
      hashScrollOffsets(in: subview, into: &hasher)
    }
  }

  private static func hasActiveScrollView(in view: UIView, skipping ignored: UIScrollView? = nil) -> Bool {
    if let scroller = view as? UIScrollView, scroller !== ignored,
       scroller.isTracking || scroller.isDragging || scroller.isDecelerating || scroller.isZooming {
      return true
    }
    for subview in view.subviews {
      if hasActiveScrollView(in: subview, skipping: ignored) { return true }
    }
    return false
  }

  public static func containsFirstResponder(_ view: UIView) -> Bool {
    if view.isFirstResponder { return true }
    for subview in view.subviews {
      if containsFirstResponder(subview) { return true }
    }
    return false
  }
}
#endif
