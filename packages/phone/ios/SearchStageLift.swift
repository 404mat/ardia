import CoreGraphics

struct StageLiftState: Equatable {
  var keyboardHeight: CGFloat
  var safeBottom: CGFloat
  var anticipated: CGFloat?
  var hasLanded: Bool
  var isShown: Bool
  var isClosing: Bool
  var reduceMotion: Bool

  var lift: CGFloat {
    guard keyboardHeight <= 0 else { return keyboardHeight }
    let rests = reduceMotion ? isShown : !isClosing && (hasLanded || (isShown && anticipated != nil))
    return rests ? max(anticipated ?? keyboardHeight, safeBottom) : keyboardHeight
  }
}
