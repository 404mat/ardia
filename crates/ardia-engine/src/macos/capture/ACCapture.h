#import <AppKit/AppKit.h>

#import "ArdiaCore.h"

NS_ASSUME_NONNULL_BEGIN

typedef void (^ACCaptureReply)(NSDictionary *_Nullable payload, NSData *_Nullable bytes, NSString *_Nullable error);

void ACCaptureTakeFrame(ArdiaCoreTab *tab, ACCaptureReply reply);
void ACCaptureCopyArea(uint64_t frame, CGRect pixels, CGSize points, ACCaptureReply reply);
void ACCaptureRelease(uint64_t frame);

NS_ASSUME_NONNULL_END
