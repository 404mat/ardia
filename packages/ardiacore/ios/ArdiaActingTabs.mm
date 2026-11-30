#import "ArdiaActingTabs.h"

#include <atomic>
#include <cmath>

const NSUInteger ArdiaActingTabsMax = 256;
const NSUInteger ArdiaActingTabIdMaxLength = 128;
const NSUInteger ArdiaActingSessionMaxLength = 128;

namespace {

const double kLargestSafeInteger = 9007199254740991.0;
const NSUInteger kRetiredSessionsKept = 32;

BOOL IsBoolean(id value) {
  return [value isKindOfClass:NSNumber.class] && CFGetTypeID((__bridge CFTypeRef)value) == CFBooleanGetTypeID();
}

BOOL SafeWholeNumber(id value, double *out) {
  if (![value isKindOfClass:NSNumber.class] || IsBoolean(value)) return NO;
  const double number = [value doubleValue];
  if (!std::isfinite(number) || number < 0 || number > kLargestSafeInteger || std::floor(number) != number) return NO;
  *out = number;
  return YES;
}

NSString *ValidSession(id session) {
  if (![session isKindOfClass:NSString.class]) return nil;
  NSString *text = session;
  if (!text.length || text.length > ArdiaActingSessionMaxLength) return nil;
  static NSCharacterSet *outside = [[NSCharacterSet characterSetWithCharactersInString:
                                                       @"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789-_"] invertedSet];
  return [text rangeOfCharacterFromSet:outside].location == NSNotFound ? [text copy] : nil;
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

std::atomic<uint64_t> gLastOwner{0};

}

BOOL ArdiaActingEpochFrom(id value, double *out) {
  if (!value || value == NSNull.null) {
    *out = 0;
    return YES;
  }
  return SafeWholeNumber(value, out);
}

@implementation ArdiaActingTabs {
  uint64_t _owner;
  uint64_t _endedOwner;
  NSString *_session;
  double _revision;
  NSSet<NSString *> *_tabs;
  NSMutableOrderedSet<NSString *> *_retired;
  NSMutableDictionary<NSString *, NSNumber *> *_epochs;
  NSMutableSet<NSString *> *_closedWhileActing;
  double _epochCounter;
}

+ (ArdiaActingTabs *)shared {
  static ArdiaActingTabs *acting = [ArdiaActingTabs new];
  return acting;
}

+ (uint64_t)newOwner {
  return ++gLastOwner;
}

- (instancetype)init {
  if ((self = [super init])) {
    _session = @"";
    _revision = -1;
    _tabs = [NSSet set];
    _retired = [NSMutableOrderedSet orderedSet];
    _epochs = [NSMutableDictionary dictionary];
    _closedWhileActing = [NSMutableSet set];
  }
  return self;
}

- (uint64_t)owner {
  return _owner;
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

- (NSUInteger)epochsKept {
  return _epochs.count;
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
  for (NSString *tab in changed) {
    if (![_tabs containsObject:tab] && [_closedWhileActing containsObject:tab]) {
      [_closedWhileActing removeObject:tab];
      [_epochs removeObjectForKey:tab];
      continue;
    }
    [_closedWhileActing removeObject:tab];
    _epochs[tab] = @(++_epochCounter);
  }
  return changed;
}

- (BOOL)mayWrite:(uint64_t)owner {
  return owner != 0 && owner > _endedOwner && owner >= _owner;
}

- (NSSet<NSString *> *)takeOwnership:(uint64_t)owner {
  if (owner == _owner) return [NSSet set];
  [self retire:_session];
  _owner = owner;
  _session = @"";
  _revision = -1;
  return [self applyTabs:[NSSet set]];
}

- (NSSet<NSString *> *)claimOwner:(uint64_t)owner {
  if (![self mayWrite:owner]) return [NSSet set];
  return [self takeOwnership:owner];
}

- (NSDictionary *)setTabs:(id)tabs revision:(id)revision session:(id)session owner:(uint64_t)owner changed:(NSSet<NSString *> **)changed {
  if (changed) *changed = [NSSet set];
  if (![self mayWrite:owner]) return [self refusal];
  NSString *validSession = ValidSession(session);
  double validRevision = 0;
  NSSet<NSString *> *validTabs = ValidTabs(tabs);
  if (!validSession || !SafeWholeNumber(revision, &validRevision) || !validTabs) return [self refusal];
  if ([_retired containsObject:validSession]) return [self refusal];
  NSMutableSet<NSString *> *moved = [[self takeOwnership:owner] mutableCopy];
  if ([validSession isEqualToString:_session]) {
    if (validRevision < _revision || (validRevision == _revision && ![validTabs isEqualToSet:_tabs])) {
      if (changed) *changed = moved;
      return [self refusal];
    }
  } else {
    [self retire:_session];
    _session = validSession;
  }
  _revision = validRevision;
  [moved unionSet:[self applyTabs:validTabs]];
  if (changed) *changed = moved;
  return @{@"applied" : @YES, @"generation" : @(_revision)};
}

- (NSSet<NSString *> *)endSessionOfOwner:(uint64_t)owner {
  if (owner == 0 || owner != _owner) return [NSSet set];
  _endedOwner = owner;
  [self retire:_session];
  _session = @"";
  _revision = -1;
  return [self applyTabs:[NSSet set]];
}

- (void)forgetTab:(NSString *)tab {
  if (!tab.length) return;
  if ([_tabs containsObject:tab]) return (void)[_closedWhileActing addObject:tab];
  [_epochs removeObjectForKey:tab];
}

- (BOOL)isActing:(NSString *)tab {
  return tab.length && [_tabs containsObject:tab];
}

- (double)epochOf:(NSString *)tab {
  return tab.length ? [_epochs[tab] doubleValue] : 0;
}

- (BOOL)epoch:(double)epoch isCurrentFor:(NSString *)tab {
  return std::isfinite(epoch) && epoch >= 0 && epoch == [self epochOf:tab];
}

@end
