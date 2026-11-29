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

}

using namespace ardia_web_view;

@implementation ArdiaWebView (ActingTabs)

+ (NSDictionary *)fieldProviderForProfile:(NSString *)profile tab:(NSString *)tab {
  return FieldProviderStateFor(profile, tab);
}

+ (void)actingChangedForTab:(NSString *)tabId {
  ArdiaCoreTab *tab = ardia_host::TabWithAppTabId(tabId);
  if (!tab) return;
  [ArdiaWebView actingChangedForOwner:tab];
  [[ArdiaTabRegistry viewForTab:tab] pushFieldProvider];
}

+ (NSDictionary *)setActingTabs:(id)tabs revision:(id)revision session:(id)session changed:(void (^)(NSString *tab))changed {
  NSSet<NSString *> *moved = nil;
  NSDictionary *reply = [ArdiaActingTabs.shared setTabs:tabs revision:revision session:session changed:&moved];
  os_log(OS_LOG_DEFAULT, "[ardiacore] acting tabs applied=%d revision=%.0f tabs=%lu changed=%lu", [reply[@"applied"] boolValue], [reply[@"generation"] doubleValue],
         (unsigned long)ArdiaActingTabs.shared.tabs.count, (unsigned long)moved.count);
  for (NSString *tab in moved) {
    [ArdiaWebView actingChangedForTab:tab];
    if (changed) changed(tab);
  }
  return reply;
}

+ (void)endActingSession:(void (^)(NSString *tab))changed {
  NSSet<NSString *> *moved = [ArdiaActingTabs.shared endSession];
  for (NSString *tab in moved) {
    [ArdiaWebView actingChangedForTab:tab];
    if (changed) changed(tab);
  }
}

+ (BOOL)tabIsActing:(NSString *)tab {
  return TabIsActing(tab);
}

@end
