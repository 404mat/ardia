#import <AppKit/AppKit.h>

NS_ASSUME_NONNULL_BEGIN

extern const CFTimeInterval kSystemPanelLastCheck;

NSIndexSet *PanelWindowNumbers(bool *_Nullable namesHidden);
NSUInteger SystemPanelWindowsOnScreen(void);
void ReportSystemPanelSight(NSIndexSet *before, NSView *page, void (^done)(NSDictionary *result));
void WatchSystemPanelUntilClosed(void (^closed)(void));

NS_ASSUME_NONNULL_END
