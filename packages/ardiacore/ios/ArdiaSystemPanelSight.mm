#import "ArdiaSystemPanelSight.h"

#import <QuartzCore/QuartzCore.h>
#import <os/log.h>

const CFTimeInterval kSystemPanelLastCheck = 1.5;

namespace {

NSString *const kSystemPanelOwner = @"AutoFillPanelService";
const CFTimeInterval kSystemPanelFirstCheck = 0.6;
enum class SystemPanelSight { Seen, Missing, Unknown };

NSDictionary<NSNumber *, NSValue *> *PanelWindowFrames(bool *namesHidden) {
  NSArray<NSDictionary *> *windows = CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID));
  const pid_t me = getpid();
  NSMutableDictionary<NSNumber *, NSValue *> *frames = [NSMutableDictionary dictionary];
  for (NSDictionary *window in windows) {
    NSString *owner = window[(id)kCGWindowOwnerName];
    if ([window[(id)kCGWindowOwnerPID] intValue] != me && !owner.length && namesHidden) *namesHidden = true;
    if (![owner isEqualToString:kSystemPanelOwner]) continue;
    CGRect bounds;
    if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
    if (bounds.size.width >= 100 && bounds.size.height >= 100) frames[window[(id)kCGWindowNumber]] = [NSValue valueWithRect:NSRectFromCGRect(bounds)];
  }
  return frames;
}

SystemPanelSight SightOfSystemPanel(NSIndexSet *before, CGRect *frame) {
  bool namesHidden = false;
  NSDictionary<NSNumber *, NSValue *> *frames = PanelWindowFrames(&namesHidden);
  for (NSNumber *number in frames) {
    if ([before containsIndex:number.unsignedIntegerValue]) continue;
    if (frame) *frame = NSRectToCGRect(frames[number].rectValue);
    return SystemPanelSight::Seen;
  }
  return namesHidden ? SystemPanelSight::Unknown : SystemPanelSight::Missing;
}

NSString *SideOfSystemPanel(NSView *page, CGRect panel) {
  id responder = page.window.firstResponder;
  if (![responder conformsToProtocol:@protocol(NSTextInputClient)] || CGRectIsEmpty(panel)) return nil;
  id<NSTextInputClient> client = responder;
  const NSRect caret = [client firstRectForCharacterRange:[client selectedRange] actualRange:nullptr];
  NSScreen *primary = NSScreen.screens.firstObject;
  if (!primary || (NSIsEmptyRect(caret) && NSEqualPoints(caret.origin, NSZeroPoint))) return nil;
  const CGFloat caretMiddle = NSHeight(primary.frame) - NSMidY(caret);
  return CGRectGetMidY(panel) >= caretMiddle ? @"below" : @"above";
}

NSUInteger gPanelHintWatch = 0;
const CFTimeInterval kPanelHintPoll = 0.25;
const CFTimeInterval kPanelHintLongest = 120;

void WatchUntilClosed(NSUInteger watch, CFTimeInterval started, void (^closed)(void)) {
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kPanelHintPoll * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    if (watch != gPanelHintWatch) return;
    bool namesHidden = false;
    const bool open = PanelWindowFrames(&namesHidden).count > 0 || namesHidden;
    if (open && CACurrentMediaTime() - started < kPanelHintLongest) return WatchUntilClosed(watch, started, closed);
    closed();
  });
}

}

NSIndexSet *PanelWindowNumbers(bool *namesHidden) {
  NSMutableIndexSet *numbers = [NSMutableIndexSet indexSet];
  for (NSNumber *number in PanelWindowFrames(namesHidden)) [numbers addIndex:number.unsignedIntegerValue];
  return numbers;
}

NSUInteger SystemPanelWindowsOnScreen() {
  return PanelWindowFrames(nullptr).count;
}

void ReportSystemPanelSight(NSIndexSet *before, NSView *page, void (^done)(NSDictionary *result)) {
  __weak NSView *weakPage = page;
  void (^answer)(SystemPanelSight, CGRect) = ^(SystemPanelSight sight, CGRect frame) {
    NSString *side = sight == SystemPanelSight::Seen ? SideOfSystemPanel(weakPage, frame) : nil;
    os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel %{public}s%{public}s%{public}@",
           sight == SystemPanelSight::Seen ? "seen" : sight == SystemPanelSight::Missing ? "missing" : "unchecked", side ? " panel=" : "", side ?: @"");
    if (sight == SystemPanelSight::Missing) return done(@{@"shown" : @NO, @"reason" : @"noPanel"});
    done(side ? @{@"shown" : @YES, @"panel" : side} : @{@"shown" : @YES});
  };
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kSystemPanelFirstCheck * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    CGRect frame = CGRectZero;
    const SystemPanelSight first = SightOfSystemPanel(before, &frame);
    if (first != SystemPanelSight::Missing) return answer(first, frame);
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)((kSystemPanelLastCheck - kSystemPanelFirstCheck) * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
      CGRect later = CGRectZero;
      const SystemPanelSight last = SightOfSystemPanel(before, &later);
      answer(last, later);
    });
  });
}

void WatchSystemPanelUntilClosed(void (^closed)(void)) {
  WatchUntilClosed(++gPanelHintWatch, CACurrentMediaTime(), closed);
}
