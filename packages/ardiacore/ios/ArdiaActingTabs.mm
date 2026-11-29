#import "ArdiaActingTabs.h"

#include <cmath>

const NSUInteger ArdiaActingTabsMax = 256;
const NSUInteger ArdiaActingTabIdMaxLength = 128;
const NSUInteger ArdiaActingSessionMaxLength = 128;

namespace {

const double kLargestSafeInteger = 9007199254740991.0;
const NSUInteger kRetiredSessionsKept = 32;
const NSUInteger kEpochsKept = 4096;

NSString *ValidSession(id session) {
  if (![session isKindOfClass:NSString.class]) return nil;
  NSString *text = session;
  if (!text.length || text.length > ArdiaActingSessionMaxLength) return nil;
  static NSCharacterSet *outside = [[NSCharacterSet characterSetWithCharactersInString:
                                                       @"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_"] invertedSet];
  return [text rangeOfCharacterFromSet:outside].location == NSNotFound ? [text copy] : nil;
}

BOOL ValidRevision(id revision, double *out) {
  if (![revision isKindOfClass:NSNumber.class] || (__bridge CFTypeRef)revision == kCFBooleanTrue ||
      (__bridge CFTypeRef)revision == kCFBooleanFalse)
    return NO;
  const double value = [revision doubleValue];
  if (!std::isfinite(value) || value < 0 || value > kLargestSafeInteger || std::floor(value) != value) return NO;
  *out = value;
  return YES;
}

NSSet<NSString *> *ValidTabs(id tabs) {
  if (![tabs isKindOfClass:NSArray.class] || [tabs count] > ArdiaActingTabsMax) return nil;
  NSMutableSet<NSString *> *valid = [NSMutableSet set];
  static NSCharacterSet *controls = NSCharacterSet.controlCharacterSet;
  for (id tab in (NSArray *)tabs) {
    if (![tab isKindOfClass:NSString.class]) return nil;
    NSString *text = tab;
    if (!text.length || text.length > ArdiaActingTabIdMaxLength || [text rangeOfCharacterFromSet:controls].location != NSNotFound) return nil;
    [valid addObject:[text copy]];
  }
  return valid;
}

}

@implementation ArdiaActingTabs {
  NSString *_session;
  double _revision;
  NSSet<NSString *> *_tabs;
  NSMutableOrderedSet<NSString *> *_retired;
  NSMutableDictionary<NSString *, NSNumber *> *_epochs;
  double _epochCounter;
}

+ (ArdiaActingTabs *)shared {
  static ArdiaActingTabs *acting = [ArdiaActingTabs new];
  return acting;
}

- (instancetype)init {
  if ((self = [super init])) {
    _session = @"";
    _revision = -1;
    _tabs = [NSSet set];
    _retired = [NSMutableOrderedSet orderedSet];
    _epochs = [NSMutableDictionary dictionary];
  }
  return self;
}

- (NSString *)session {
  return _session;
}

- (double)revision {
  return _revision;
}

- (NSSet<NSString *> *)tabs {
  return _tabs;
}

- (NSDictionary *)refusal {
  return @{@"applied" : @NO, @"generation" : @(_revision)};
}

- (void)retire:(NSString *)session {
  if (!session.length) return;
  [_retired removeObject:session];
  [_retired addObject:session];
  while (_retired.count > kRetiredSessionsKept) [_retired removeObjectAtIndex:0];
}

- (NSSet<NSString *> *)applyTabs:(NSSet<NSString *> *)next {
  NSMutableSet<NSString *> *changed = [_tabs mutableCopy];
  [changed minusSet:next];
  NSMutableSet<NSString *> *entered = [next mutableCopy];
  [entered minusSet:_tabs];
  [changed unionSet:entered];
  _tabs = [next copy];
  if (_epochs.count + changed.count > kEpochsKept)
    for (NSString *tab in _epochs.allKeys)
      if (![_tabs containsObject:tab]) [_epochs removeObjectForKey:tab];
  for (NSString *tab in changed) _epochs[tab] = @(++_epochCounter);
  return changed;
}

- (NSDictionary *)setTabs:(id)tabs revision:(id)revision session:(id)session changed:(NSSet<NSString *> **)changed {
  if (changed) *changed = [NSSet set];
  NSString *validSession = ValidSession(session);
  double validRevision = 0;
  NSSet<NSString *> *validTabs = ValidTabs(tabs);
  if (!validSession || !ValidRevision(revision, &validRevision) || !validTabs) return [self refusal];
  if ([_retired containsObject:validSession]) return [self refusal];
  if ([validSession isEqualToString:_session]) {
    if (validRevision < _revision) return [self refusal];
    if (validRevision == _revision) {
      if (![validTabs isEqualToSet:_tabs]) return [self refusal];
      return @{@"applied" : @YES, @"generation" : @(_revision)};
    }
  } else {
    [self retire:_session];
    _session = validSession;
  }
  _revision = validRevision;
  NSSet<NSString *> *moved = [self applyTabs:validTabs];
  if (changed) *changed = moved;
  return @{@"applied" : @YES, @"generation" : @(_revision)};
}

- (NSSet<NSString *> *)endSession {
  [self retire:_session];
  _session = @"";
  _revision = -1;
  return [self applyTabs:[NSSet set]];
}

- (BOOL)isActing:(NSString *)tab {
  return tab.length && [_tabs containsObject:tab];
}

- (double)epochOf:(NSString *)tab {
  return tab.length ? [_epochs[tab] doubleValue] : 0;
}

- (BOOL)epoch:(double)epoch isCurrentFor:(NSString *)tab {
  return std::isfinite(epoch) && epoch >= [self epochOf:tab];
}

@end
