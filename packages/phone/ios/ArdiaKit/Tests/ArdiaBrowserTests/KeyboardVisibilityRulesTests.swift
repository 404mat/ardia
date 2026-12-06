import ArdiaBrowser
import CoreGraphics
import Testing

struct KeyboardVisibilityRulesTests {
  @Test func `keyboard frame overlapping window counts as visible and offscreen frame does not`() {
    let window = CGRect(x: 0, y: 0, width: 466, height: 678)
    #expect(KeyboardVisibilityRules.isVisible(endFrameInWindow: CGRect(x: 0, y: 340, width: 466, height: 338), windowBounds: window))
    #expect(!KeyboardVisibilityRules.isVisible(endFrameInWindow: CGRect(x: 0, y: 678, width: 466, height: 338), windowBounds: window))
    #expect(!KeyboardVisibilityRules.isVisible(endFrameInWindow: .zero, windowBounds: window))
    #expect(!KeyboardVisibilityRules.isVisible(endFrameInWindow: .null, windowBounds: window))
  }
}
