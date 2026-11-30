#import "ArdiaNowPlaying.h"

#include <cmath>

namespace {

template <typename T>
T *Field(NSDictionary *d, NSString *key) {
  id value = d[key];
  return [value isKindOfClass:[T class]] ? value : nil;
}

NSString *Text(NSDictionary *d, NSString *key, NSUInteger max) {
  NSString *s = Field<NSString>(d, key);
  if (s.length <= max) return s;
  return [s substringToIndex:[s rangeOfComposedCharacterSequenceAtIndex:max].location];
}

bool Finite(NSDictionary *d, NSString *key, double *out) {
  NSNumber *n = Field<NSNumber>(d, key);
  if (!n || !std::isfinite(n.doubleValue)) return false;
  *out = n.doubleValue;
  return true;
}

NSDictionary *Sanitized(NSDictionary *d, BOOL main) {
  NSString *state = Field<NSString>(d, @"playbackState");
  if (![@[ @"none", @"paused", @"playing" ] containsObject:state]) state = @"none";
  NSMutableArray *actions = [NSMutableArray array];
  for (id action in Field<NSArray>(d, @"actions"))
    if ([action isKindOfClass:NSString.class] && [action length] <= 64 && actions.count < 32) [actions addObject:action];
  double position = 0, duration = 0, rate = 1, timestamp = 0;
  Finite(d, @"position", &position);
  const bool hasDuration = Finite(d, @"duration", &duration) && duration >= 0;
  Finite(d, @"playbackRate", &rate);
  Finite(d, @"timestamp", &timestamp);
  return @{
    @"title" : Text(d, @"title", 1024) ?: @"",
    @"artist" : Text(d, @"artist", 1024) ?: @"",
    @"album" : Text(d, @"album", 1024) ?: @"",
    @"artwork" : Text(d, @"artwork", 1 << 20) ?: NSNull.null,
    @"playbackState" : state,
    @"position" : @(MAX(position, 0)),
    @"duration" : hasDuration ? @(duration) : NSNull.null,
    @"playbackRate" : @(rate),
    @"timestamp" : @(timestamp),
    @"hasVideo" : @([Field<NSNumber>(d, @"hasVideo") boolValue]),
    @"actions" : actions,
    @"controllable" : @([Field<NSNumber>(d, @"controllable") boolValue]),
    @"loop" : @([Field<NSNumber>(d, @"loop") boolValue]),
  };
}

constexpr NSUInteger kMaxReportingFrames = 32;

}

@implementation ArdiaNowPlaying {
  NSMutableDictionary<NSString *, NSDictionary *> *_frames;
  NSMutableSet<NSString *> *_mainFrames;
  BOOL _routing;
}

- (instancetype)init {
  if ((self = [super init])) {
    _frames = [NSMutableDictionary dictionary];
    _mainFrames = [NSMutableSet set];
  }
  return self;
}

- (BOOL)isEmpty {
  return _frames.count == 0;
}

- (NSDictionary *)selected {
  return _frame ? _frames[_frame] : nil;
}

- (BOOL)verified:(NSString *)frame {
  return !_routing || [_mainFrames containsObject:frame] || [frame isEqualToString:_routedFrame];
}

- (NSInteger)rank:(NSString *)frame {
  NSDictionary *state = frame ? _frames[frame] : nil;
  if (!state || ![self verified:frame]) return -1;
  return ([frame isEqualToString:_routedFrame] ? 8 : 0) + ([state[@"controllable"] boolValue] ? 4 : 0) +
         ([state[@"playbackState"] isEqual:@"playing"] ? 2 : 0) + ([_mainFrames containsObject:frame] ? 1 : 0);
}

- (void)choose:(NSString *)preferred {
  _frame = [self rank:preferred] >= 0 ? preferred : nil;
  for (NSString *other in _frames)
    if ([self rank:other] > [self rank:_frame]) _frame = other;
  if ([self rank:_frame] < 0) _frame = nil;
}

- (NSDictionary *)noteFrame:(NSString *)frame page:(id)page main:(BOOL)main {
  return [self note:frame page:page main:main];
}

- (NSDictionary *)noteFrame:(NSString *)frame page:(id)page main:(BOOL)main routed:(NSString *)routed {
  _routing = YES;
  _routedFrame = [routed copy];
  return [self note:frame page:page main:main];
}

- (NSDictionary *)note:(NSString *)frame page:(id)page main:(BOOL)main {
  NSDictionary *dict = [page isKindOfClass:NSDictionary.class] && [page count] ? page : nil;
  if (dict && !_frames[frame] && _frames.count >= kMaxReportingFrames && !main && ![frame isEqualToString:_routedFrame]) dict = nil;
  if (dict) {
    _frames[frame] = Sanitized(dict, main);
    if (main) [_mainFrames addObject:frame];
    else [_mainFrames removeObject:frame];
  } else {
    [_frames removeObjectForKey:frame];
    [_mainFrames removeObject:frame];
  }
  [self choose:dict ? frame : _frames.allKeys.firstObject];
  return self.selected;
}

- (BOOL)route:(NSString *)routed {
  NSString *before = _frame;
  _routing = YES;
  _routedFrame = [routed copy];
  [self choose:_frame];
  return before != _frame && ![before isEqualToString:_frame];
}

- (BOOL)forgetFrame:(NSString *)frame {
  if (!frame || !_frames[frame]) return NO;
  NSString *before = _frame;
  [_frames removeObjectForKey:frame];
  [_mainFrames removeObject:frame];
  [self choose:[before isEqualToString:frame] ? nil : before];
  return before != _frame && ![before isEqualToString:_frame];
}

- (BOOL)reset {
  const BOOL had = _frames.count > 0;
  [_frames removeAllObjects];
  [_mainFrames removeAllObjects];
  _frame = nil;
  _routedFrame = nil;
  _routing = NO;
  return had;
}

@end
