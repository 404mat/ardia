#import "ArdiaWebViewInternal.h"
#import "ArdiaActingTabs.h"
#import "ArdiaRuntime.h"

#import <os/log.h>

using namespace ardia_runtime;

namespace ardia_web_view {

NSDictionary *FieldProviderStateFor(NSString *profile, NSString *tab) {
  NSDictionary *provider = FieldProviderFor(profile);
  if (!provider) return nil;
  ArdiaActingTabs *acting = ArdiaActingTabs.shared;
  const double epoch = [acting epochOf:tab];
  if (![acting isActing:tab] && epoch <= 0) return provider;
  NSMutableDictionary *state = [provider mutableCopy];
  if ([acting isActing:tab]) state[@"acting"] = @YES;
  if (epoch > 0) state[@"actingEpoch"] = @(epoch);
  return state;
}

NSString *FieldProviderJSON(NSString *profile, NSString *tab) {
  NSDictionary *state = FieldProviderStateFor(profile, tab);
  return state ? JSONText(state) : @"false";
}

BOOL TabIsActing(NSString *tab) {
  return [ArdiaActingTabs.shared isActing:tab];
}

void ForgetActingTab(NSString *tab) {
  [ArdiaActingTabs.shared forgetTab:tab];
}

}

using namespace ardia_web_view;

namespace {

void AnnounceActingChanges(NSSet<NSString *> *moved, void (^changed)(NSString *tab)) {
  for (NSString *tab in moved) {
    [ArdiaWebView endFieldProviderQueriesOfTab:tab];
    ArdiaCoreTab *core = ardia_host::TabWithAppTabId(tab);
    if (core) [[ArdiaTabRegistry viewForTab:core] pushFieldProvider];
    if (changed) changed(tab);
  }
}

}

@implementation ArdiaWebView (ActingTabs)

+ (NSDictionary *)fieldProviderForProfile:(NSString *)profile tab:(NSString *)tab {
  return FieldProviderStateFor(profile, tab);
}

+ (uint64_t)newActingOwner {
  return [ArdiaActingTabs newOwner];
}

+ (void)claimActingOwner:(uint64_t)owner changed:(void (^)(NSString *tab))changed {
  NSSet<NSString *> *moved = [ArdiaActingTabs.shared claimOwner:owner];
  os_log(OS_LOG_DEFAULT, "[ardiacore] acting owner claimed active=%d changed=%lu", ArdiaActingTabs.shared.owner == owner, (unsigned long)moved.count);
  AnnounceActingChanges(moved, changed);
}

+ (NSDictionary *)setActingTabs:(id)tabs revision:(id)revision session:(id)session owner:(uint64_t)owner changed:(void (^)(NSString *tab))changed {
  NSSet<NSString *> *moved = nil;
  ArdiaActingTabs *acting = ArdiaActingTabs.shared;
  NSDictionary *reply = [acting setTabs:tabs revision:revision session:session owner:owner changed:&moved];
  os_log(OS_LOG_DEFAULT, "[ardiacore] acting tabs applied=%d revision=%.0f tabs=%lu changed=%lu", [reply[@"applied"] boolValue], [reply[@"generation"] doubleValue],
         (unsigned long)acting.tabs.count, (unsigned long)moved.count);
  AnnounceActingChanges(moved, changed);
  if (![reply[@"applied"] boolValue]) return reply;
  NSMutableArray<NSString *> *busy = [NSMutableArray array];
  for (NSString *tab in acting.tabs)
    if (SystemPanelBusyFor(tab)) [busy addObject:tab];
  if (!busy.count) return reply;
  os_log(OS_LOG_DEFAULT, "[ardiacore] acting tabs with a Passwords panel request in flight=%lu", (unsigned long)busy.count);
  NSMutableDictionary *withBusy = [reply mutableCopy];
  withBusy[@"busy"] = busy;
  return withBusy;
}

+ (void)endActingSessionOfOwner:(uint64_t)owner changed:(void (^)(NSString *tab))changed {
  NSSet<NSString *> *moved = [ArdiaActingTabs.shared endSessionOfOwner:owner];
  os_log(OS_LOG_DEFAULT, "[ardiacore] acting owner ended active=%d changed=%lu", ArdiaActingTabs.shared.owner == owner, (unsigned long)moved.count);
  AnnounceActingChanges(moved, changed);
}

+ (void)forgetActingTab:(NSString *)tab {
  ForgetActingTab(tab);
}

+ (nullable NSNumber *)actingEpochFrom:(id)value {
  double epoch = 0;
  return ArdiaActingEpochFrom(value, &epoch) ? @(epoch) : nil;
}

@end
