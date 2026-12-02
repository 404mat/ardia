#import "ACCapture.h"

static const NSTimeInterval kCapturePictureTimeout = 1.0;
static const NSUInteger kMostKeptFrames = 6;

static dispatch_queue_t CaptureWork(void) {
  static dispatch_queue_t queue;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    dispatch_queue_attr_t serial = dispatch_queue_attr_make_with_qos_class(DISPATCH_QUEUE_SERIAL, QOS_CLASS_USER_INITIATED, 0);
    queue = dispatch_queue_create("com.ardia.capture", serial);
  });
  return queue;
}

static NSMutableDictionary<NSNumber *, id> *KeptFrames(void) {
  static NSMutableDictionary<NSNumber *, id> *frames;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    frames = [NSMutableDictionary dictionary];
  });
  return frames;
}

static NSMutableArray<NSNumber *> *KeptOrder(void) {
  static NSMutableArray<NSNumber *> *order;
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    order = [NSMutableArray array];
  });
  return order;
}

static uint64_t gLastFrame = 0;

static uint64_t KeepFrame(CGImageRef image) {
  const uint64_t frame = ++gLastFrame;
  KeptFrames()[@(frame)] = (__bridge id)image;
  [KeptOrder() addObject:@(frame)];
  while (KeptOrder().count > kMostKeptFrames) {
    [KeptFrames() removeObjectForKey:KeptOrder().firstObject];
    [KeptOrder() removeObjectAtIndex:0];
  }
  return frame;
}

static CGImageRef CreateSRGBFrame(CGImageRef picture, NSMutableData *__autoreleasing *pixels) {
  const size_t width = CGImageGetWidth(picture);
  const size_t height = CGImageGetHeight(picture);
  if (width == 0 || height == 0) return NULL;
  CGColorSpaceRef space = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  NSMutableData *buffer = [NSMutableData dataWithLength:width * height * 4];
  CGContextRef context = CGBitmapContextCreate(buffer.mutableBytes, width, height, 8, width * 4, space,
                                               (CGBitmapInfo)kCGImageAlphaPremultipliedFirst | kCGBitmapByteOrder32Little);
  CGColorSpaceRelease(space);
  if (!context) return NULL;
  CGContextSetBlendMode(context, kCGBlendModeCopy);
  CGContextDrawImage(context, CGRectMake(0, 0, width, height), picture);
  CGImageRef frame = CGBitmapContextCreateImage(context);
  CGContextRelease(context);
  *pixels = buffer;
  return frame;
}

void ACCaptureTakeFrame(ArdiaCoreTab *tab, ACCaptureReply reply) {
  NSView *page = tab.view;
  if (!page.window || page.isHiddenOrHasHiddenAncestor) {
    reply(@{@"taken" : @NO}, nil, nil);
    return;
  }
  const NSSize points = page.frame.size;
  [tab copyPicture:kCapturePictureTimeout
        completion:^(CGImageRef picture) {
          if (!picture) {
            reply(@{@"taken" : @NO}, nil, nil);
            return;
          }
          CGImageRetain(picture);
          dispatch_async(CaptureWork(), ^{
            NSMutableData *pixels = nil;
            CGImageRef frame = CreateSRGBFrame(picture, &pixels);
            CGImageRelease(picture);
            dispatch_async(dispatch_get_main_queue(), ^{
              if (!frame) {
                reply(@{@"taken" : @NO}, nil, nil);
                return;
              }
              NSDictionary *payload = @{
                @"taken" : @YES,
                @"frame" : @(KeepFrame(frame)),
                @"width" : @(CGImageGetWidth(frame)),
                @"height" : @(CGImageGetHeight(frame)),
                @"pointsWidth" : @(points.width),
                @"pointsHeight" : @(points.height),
              };
              CGImageRelease(frame);
              reply(payload, pixels, nil);
            });
          });
        }];
}

static void EncodeAndCopy(CGImageRef image, CGSize points, ACCaptureReply reply) {
  CGImageRetain(image);
  dispatch_async(CaptureWork(), ^{
    NSBitmapImageRep *drawn = [[NSBitmapImageRep alloc] initWithCGImage:image];
    CGImageRelease(image);
    drawn.size = points;
    NSData *png = [drawn representationUsingType:NSBitmapImageFileTypePNG properties:@{}];
    NSData *tiff = drawn.TIFFRepresentation;
    const NSInteger width = drawn.pixelsWide;
    const NSInteger height = drawn.pixelsHigh;
    dispatch_async(dispatch_get_main_queue(), ^{
      if (!png.length || !tiff.length) {
        reply(nil, nil, @"unencodable");
        return;
      }
      NSPasteboardItem *item = [[NSPasteboardItem alloc] init];
      if (![item setData:png forType:NSPasteboardTypePNG] || ![item setData:tiff forType:NSPasteboardTypeTIFF]) {
        reply(nil, nil, @"unwritable");
        return;
      }
      NSPasteboard *board = NSPasteboard.generalPasteboard;
      [board clearContents];
      if (![board writeObjects:@[ item ]]) {
        reply(nil, nil, @"unwritable");
        return;
      }
      reply(@{@"width" : @(width), @"height" : @(height)}, png, nil);
    });
  });
}

void ACCaptureCopyArea(uint64_t frame, CGRect pixels, CGSize points, ACCaptureReply reply) {
  id kept = KeptFrames()[@(frame)];
  if (!kept) {
    reply(nil, nil, @"the frame is gone");
    return;
  }
  CGImageRef image = (__bridge CGImageRef)kept;
  const CGRect bounds = CGRectMake(0, 0, CGImageGetWidth(image), CGImageGetHeight(image));
  const CGRect area = CGRectIntersection(CGRectIntegral(pixels), bounds);
  if (CGRectIsEmpty(area) || points.width <= 0 || points.height <= 0) {
    reply(nil, nil, @"nothing to copy");
    return;
  }
  CGImageRef cropped = CGImageCreateWithImageInRect(image, area);
  if (!cropped) {
    reply(nil, nil, @"nothing to copy");
    return;
  }
  EncodeAndCopy(cropped, points, reply);
  CGImageRelease(cropped);
}

void ACCaptureCopyImage(NSData *encoded, CGFloat backing, ACCaptureReply reply) {
  dispatch_async(CaptureWork(), ^{
    CGImageSourceRef source = CGImageSourceCreateWithData((__bridge CFDataRef)encoded, NULL);
    CGImageRef decoded = source ? CGImageSourceCreateImageAtIndex(source, 0, NULL) : NULL;
    if (source) CFRelease(source);
    NSMutableData *pixels = nil;
    CGImageRef frame = decoded ? CreateSRGBFrame(decoded, &pixels) : NULL;
    if (decoded) CGImageRelease(decoded);
    dispatch_async(dispatch_get_main_queue(), ^{
      if (!frame) {
        reply(nil, nil, @"undecodable");
        return;
      }
      const CGFloat scale = backing > 0 ? backing : 1;
      const CGSize points = CGSizeMake(CGImageGetWidth(frame) / scale, CGImageGetHeight(frame) / scale);
      EncodeAndCopy(frame, points, reply);
      CGImageRelease(frame);
    });
  });
}

void ACCaptureRelease(uint64_t frame) {
  [KeptFrames() removeObjectForKey:@(frame)];
  [KeptOrder() removeObject:@(frame)];
}
