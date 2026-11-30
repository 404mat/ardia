#import "ArdiaWebViewInternal.h"
#import "ArdiaActingTabs.h"
#import "ArdiaLaunchConfig.h"
#import "ArdiaRuntime.h"
#import "ArdiaSystemPanelSight.h"

#import <objc/message.h>
#import <objc/runtime.h>
#import <os/log.h>

#include <cmath>

using namespace ardia_web_view;
using namespace ardia_runtime;

namespace {

NSDictionary<NSString *, NSDictionary *> *gFieldProviders = @{};
double gFieldProviderGeneration = -1;
NSString *gFieldProviderSession = @"";
const NSTimeInterval kFocusQuerySeconds = 0.2;
NSString *const kInsertFromPasswordsAction = @"_handleInsertFromPasswordsCommand:";
NSString *const kShowOrHideAutoFill = @"_showOrHideAutoFillForCurrentTextInputContextIfAppropriate";
const CFTimeInterval kAutoFillHeuristicsHold = 1.5;
CFTimeInterval gHoldAutoFillHeuristicsUntil = 0;
bool gAutoFillPassSkipped = false;
IMP gShowOrHideAutoFill = nullptr;
NSView *__weak gHeldPage = nil;
NSString *gPanelTab = nil;
CFTimeInterval gPanelSentAt = 0;
const CFTimeInterval kSystemPanelInterval = 0.6;
const NSUInteger kVerificationCodesPerPage = 8;

NSDictionary *const kPluginActing = @{@"shown" : @NO, @"reason" : @"pluginActing"};

BOOL ProviderWants(NSDictionary *provider, NSString *field) {
  if ([field isEqualToString:@"code"]) return Flag(provider, @"oneTimeCode");
  if ([field isEqualToString:@"username"] || [field isEqualToString:@"password"]) return Flag(provider, @"login");
  return NO;
}

}

namespace ardia_web_view {

NSDictionary *FieldProviderFor(NSString *profile) {
  return gFieldProviders[ardia_host::OriginalProfileName(profile ?: @"")];
}

}

namespace {

static NSMapTable<id, NSMutableDictionary *> *FieldProviderPages() {
  static NSMapTable *pages = [NSMapTable weakToStrongObjectsMapTable];
  return pages;
}

static NSMutableDictionary *FieldProviderPage(id owner) {
  if (!owner) return nil;
  NSMutableDictionary *page = [FieldProviderPages() objectForKey:owner];
  if (!page) {
    page = [NSMutableDictionary dictionaryWithDictionary:@{@"navigation" : @0, @"tokens" : [NSMutableDictionary dictionary]}];
    [FieldProviderPages() setObject:page forKey:owner];
  }
  return page;
}

static NSURL *VerificationSetupURL(NSString *text) {
  if (![text isKindOfClass:NSString.class] || !text.length || text.length > 2048) return nil;
  NSURLComponents *parts = [NSURLComponents componentsWithString:text];
  NSString *scheme = parts.scheme.lowercaseString, *host = parts.host.lowercaseString;
  if (!scheme || !host) return nil;
  BOOL (^has)(NSString *) = ^BOOL(NSString *name) {
    for (NSURLQueryItem *item in parts.queryItems)
      if ([item.name.lowercaseString isEqualToString:name] && item.value.length) return YES;
    return NO;
  };
  const BOOL valid = ([scheme isEqualToString:@"otpauth"] && ([host isEqualToString:@"totp"] || [host isEqualToString:@"hotp"]) && has(@"secret")) ||
                     ([scheme isEqualToString:@"otpauth-migration"] && [host isEqualToString:@"offline"] && has(@"data"));
  return valid ? parts.URL : nil;
}

static NSURL *VerificationCodeHandler(NSURL *url) {
  return url ? [NSWorkspace.sharedWorkspace URLForApplicationToOpenURL:url] : nil;
}

static NSString *AppName(NSURL *app) {
  if (!app) return nil;
  NSString *name = [NSFileManager.defaultManager displayNameAtPath:app.path];
  return [name.pathExtension isEqualToString:@"app"] ? name.stringByDeletingPathExtension : name;
}

static BOOL EditsWebText(NSResponder *responder, NSView *page) {
  if (![responder isKindOfClass:NSView.class] || !page || ![(NSView *)responder isDescendantOf:page]) return NO;
  SEL inputType = NSSelectorFromString(@"textInputType");
  if ([responder respondsToSelector:inputType]) {
    const char *returns = [responder methodSignatureForSelector:inputType].methodReturnType;
    const char kind = returns ? returns[0] : 0;
    if (kind == 'i' || kind == 'I') return ((int (*)(id, SEL))objc_msgSend)(responder, inputType) != 0;
    if (kind == 'q' || kind == 'Q' || kind == 'l' || kind == 'L') return ((long (*)(id, SEL))objc_msgSend)(responder, inputType) != 0;
    return NO;
  }
  return [responder conformsToProtocol:@protocol(NSTextInputClient)] && ((NSView *)responder).inputContext != nil;
}

static BOOL SystemPanelActionExists() {
  return NSClassFromString(@"NSAutoFillHeuristicController") && [NSApplication instancesRespondToSelector:NSSelectorFromString(kInsertFromPasswordsAction)];
}


id AutoFillController() {
  Class heuristic = NSClassFromString(@"NSAutoFillHeuristicController");
  SEL shared = NSSelectorFromString(@"sharedInstance");
  return [heuristic respondsToSelector:shared] ? ((id (*)(id, SEL))objc_msgSend)(heuristic, shared) : nil;
}

void RunSkippedAutoFillPass() {
  if (!gAutoFillPassSkipped || !gShowOrHideAutoFill) return;
  gAutoFillPassSkipped = false;
  os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel hold ended, replaying AppKit's autofill pass");
  if (id controller = AutoFillController()) ((void (*)(id, SEL))gShowOrHideAutoFill)(controller, NSSelectorFromString(kShowOrHideAutoFill));
}

void EndAutoFillHold() {
  gHoldAutoFillHeuristicsUntil = 0;
  gHeldPage = nil;
  RunSkippedAutoFillPass();
}

bool HoldStillCoversResponder() {
  NSView *page = gHeldPage;
  NSResponder *responder = page.window.firstResponder;
  return page && [responder isKindOfClass:NSView.class] && [(NSView *)responder isDescendantOf:page];
}

bool AutoFillHeuristicsHeld() {
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    Class heuristic = NSClassFromString(@"NSAutoFillHeuristicController");
    SEL sel = NSSelectorFromString(kShowOrHideAutoFill);
    Method method = heuristic ? class_getInstanceMethod(heuristic, sel) : nullptr;
    if (!method) return;
    IMP original = method_getImplementation(method);
    method_setImplementation(method, imp_implementationWithBlock(^(id controller) {
      if (CACurrentMediaTime() < gHoldAutoFillHeuristicsUntil) {
        if (HoldStillCoversResponder()) {
          gAutoFillPassSkipped = true;
          return;
        }
        gHoldAutoFillHeuristicsUntil = 0;
        gHeldPage = nil;
        gAutoFillPassSkipped = false;
        os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel hold ended early: the responder left the page");
      }
      ((void (*)(id, SEL))original)(controller, sel);
    }));
    gShowOrHideAutoFill = original;
  });
  return gShowOrHideAutoFill != nullptr;
}

void HoldAutoFillHeuristics(NSView *page) {
  const CFTimeInterval until = CACurrentMediaTime() + kAutoFillHeuristicsHold;
  gHoldAutoFillHeuristicsUntil = until;
  gHeldPage = page;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kAutoFillHeuristicsHold * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    if (gHoldAutoFillHeuristicsUntil != until) return;
    EndAutoFillHold();
  });
}

NSString *LoggedFieldKind(NSString *field) {
  if (!field) return @"-";
  return [@[ @"username", @"password", @"code" ] containsObject:field] ? field : @"other";
}

NSString *PanelHintJSON(NSString *label, NSString *side) {
  static NSRegularExpression *pattern = [NSRegularExpression regularExpressionWithPattern:@"^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$" options:0 error:nil];
  if (![label isKindOfClass:NSString.class] || ![pattern firstMatchInString:label options:0 range:NSMakeRange(0, label.length)]) return nil;
  if (![@[ @"above", @"below" ] containsObject:side ?: @""]) return nil;
  return JSONText(@{@"label" : label, @"side" : side});
}

void NotePanelSent(NSString *tab) {
  gPanelTab = tab.length ? [tab copy] : nil;
  gPanelSentAt = CACurrentMediaTime();
}

void OpenSystemPanel(NSView *page, NSString *tab, void (^done)(NSDictionary *result)) {
  static CFTimeInterval lastAt = -kSystemPanelInterval;
  NSWindow *window = page.window;
  if (!SystemPanelActionExists()) return done(@{@"shown" : @NO, @"reason" : @"unavailable"});
  if (!window.isKeyWindow) return done(@{@"shown" : @NO, @"reason" : @"notKey"});
  if (!EditsWebText(window.firstResponder, page)) return done(@{@"shown" : @NO, @"reason" : @"notEditing"});
  const CFTimeInterval now = CACurrentMediaTime();
  if (now - lastAt < kSystemPanelInterval) return done(@{@"shown" : @NO, @"reason" : @"throttled"});
  if (TabIsActing(tab)) return done(kPluginActing);
  lastAt = now;
  ArdiaLaunchConfig *config = ArdiaLaunchConfig.shared;
  if (config.background && ![config testFlag:@"applePasswordsPanel"]) {
    os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel (background mode, not shown) responder=%{public}s",
           class_getName([window.firstResponder class]));
    NotePanelSent(tab);
    return done(@{@"shown" : @YES});
  }
  NSIndexSet *before = PanelWindowNumbers(nullptr);
  const bool held = AutoFillHeuristicsHeld();
  if (held) HoldAutoFillHeuristics(page);
  SEL action = NSSelectorFromString(kInsertFromPasswordsAction);
  NSMenuItem *item = [[NSMenuItem alloc] initWithTitle:@"AutoFill" action:action keyEquivalent:@""];
  id target = [NSApp targetForAction:action to:nil from:item];
  const BOOL sent = target && [NSApp sendAction:action to:target from:item];
  if (sent) NotePanelSent(tab);
  os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel responder=%{public}s target=%{public}s sent=%d held=%d", class_getName([window.firstResponder class]),
         class_getName([target class]), sent, held);
  if (!sent) {
    if (held) EndAutoFillHold();
    return done(@{@"shown" : @NO, @"reason" : @"refused"});
  }
  if ([config testFlag:@"systemPanelRace"]) {
    id controller = AutoFillController();
    SEL pass = NSSelectorFromString(kShowOrHideAutoFill);
    if ([controller respondsToSelector:pass]) ((void (*)(id, SEL))objc_msgSend)(controller, pass);
  }
  ReportSystemPanelSight(before, page, done);
}

}

namespace ardia_web_view {

BOOL SystemPanelBusyFor(NSString *tab) {
  if (!tab.length || ![gPanelTab isEqualToString:tab]) return NO;
  if (CACurrentMediaTime() - gPanelSentAt < kSystemPanelLastCheck || SystemPanelWindowsOnScreen() > 0) return YES;
  gPanelTab = nil;
  return NO;
}

}

@implementation ArdiaWebView (FieldProviders)

+ (BOOL)setFieldProviders:(NSArray<NSDictionary *> *)profiles generation:(double)generation session:(NSString *)session {
  if (!std::isfinite(generation) || !session.length) return NO;
  const BOOL newSession = ![session isEqualToString:gFieldProviderSession];
  if (!newSession && generation < gFieldProviderGeneration) return NO;
  NSMutableDictionary<NSString *, NSDictionary *> *providers = [NSMutableDictionary dictionary];
  for (NSDictionary *entry in profiles) {
    if (![entry isKindOfClass:NSDictionary.class]) continue;
    NSString *profile = Field<NSString>(entry, @"profile");
    NSArray *fields = Field<NSArray>(entry, @"fields") ?: @[];
    const BOOL login = [fields containsObject:@"login"], oneTimeCode = [fields containsObject:@"oneTimeCode"], codeSetup = Flag(entry, @"codeSetup");
    if (!profile || !(login || oneTimeCode || codeSetup)) continue;
    providers[ardia_host::OriginalProfileName(profile)] =
        @{@"login" : @(login), @"oneTimeCode" : @(oneTimeCode), @"codeSetup" : @(codeSetup), @"generation" : @(generation)};
  }
  const BOOL changed = newSession || generation != gFieldProviderGeneration || ![providers isEqualToDictionary:gFieldProviders];
  gFieldProviderSession = [session copy];
  gFieldProviderGeneration = generation;
  gFieldProviders = providers;
  if (!changed) return YES;
  for (NSMutableDictionary *page in FieldProviderPages().objectEnumerator) {
    [page removeObjectForKey:@"focus"];
    [page removeObjectForKey:@"focusSeq"];
    [page[@"tokens"] removeAllObjects];
  }
  for (ArdiaWebView *view in LiveViews().allObjects) [view pushFieldProvider];
  return YES;
}

+ (NSDictionary *)fieldProviderForProfile:(NSString *)profile {
  return FieldProviderFor(profile);
}

+ (void)endFieldProviderQueriesOfTab:(NSString *)tab {
  if (!tab.length) return;
  NSMutableArray<void (^)(NSDictionary *)> *ended = [NSMutableArray array];
  for (NSMutableDictionary *page in [FieldProviderPages().objectEnumerator allObjects]) {
    if (![page[@"tab"] isEqualToString:tab]) continue;
    [page removeObjectForKey:@"focus"];
    NSDictionary *pending = page[@"queryPending"];
    [page removeObjectForKey:@"query"];
    [page removeObjectForKey:@"queryPending"];
    if (pending[@"completion"]) [ended addObject:pending[@"completion"]];
  }
  for (void (^completion)(NSDictionary *) in ended) completion(kPluginActing);
}

+ (NSDictionary<NSString *, NSNumber *> *)systemPanelAvailability {
  Class heuristic = NSClassFromString(@"NSAutoFillHeuristicController");
  const BOOL action = SystemPanelActionExists();
  return @{
    @"chromium" : @(action && [heuristic respondsToSelector:NSSelectorFromString(@"_inputContextForChromiumSecureTextFieldFromResponder:")]),
    @"webkit" : @(action),
  };
}

+ (NSString *)otpauthHandlerName {
  return AppName(VerificationCodeHandler([NSURL URLWithString:@"otpauth://totp/Ardia?secret=A"]));
}

+ (void)noteFieldFocus:(NSString *)field sequence:(double)sequence generation:(double)generation epoch:(double)epoch query:(NSString *)query owner:(id)owner tab:(NSString *)tab {
  if (generation != gFieldProviderGeneration || !std::isfinite(sequence) || sequence < 1) return;
  if (![ArdiaActingTabs.shared epoch:epoch isCurrentFor:tab]) return;
  NSMutableDictionary *page = FieldProviderPage(owner);
  if (tab.length) page[@"tab"] = tab;
  if (sequence <= [page[@"focusSeq"] doubleValue]) return;
  page[@"focusSeq"] = @(sequence);
  if ([@[ @"username", @"password", @"code" ] containsObject:field ?: @""]) page[@"focus"] = field;
  else [page removeObjectForKey:@"focus"];
  if (!query.length || ![query isEqualToString:page[@"query"]]) return;
  NSDictionary *pending = page[@"queryPending"];
  [page removeObjectForKey:@"query"];
  [page removeObjectForKey:@"queryPending"];
  void (^completion)(NSDictionary *) = pending[@"completion"];
  if (CACurrentMediaTime() > [pending[@"deadline"] doubleValue]) return completion(@{@"shown" : @NO, @"reason" : @"notFocused"});
  [ArdiaWebView requestSystemPanelIn:pending[@"view"]
                               owner:owner
                                 tab:pending[@"tab"]
                             profile:pending[@"profile"]
                               field:nil
                          generation:[pending[@"generation"] doubleValue]
                               epoch:[pending[@"actingEpoch"] doubleValue]
                          completion:completion];
}

+ (void)querySystemPanelIn:(NSView *)view
                     owner:(id)owner
                       tab:(NSString *)tab
                   profile:(NSString *)profile
                generation:(double)generation
                       ask:(void (^)(NSString *query))ask
                completion:(void (^)(NSDictionary *result))completion {
  if (TabIsActing(tab)) return completion(kPluginActing);
  if (!FieldProviderFor(profile)) return completion(@{@"shown" : @NO, @"reason" : @"noProvider"});
  if (generation >= 0 && generation != gFieldProviderGeneration) return completion(@{@"shown" : @NO, @"reason" : @"stale"});
  NSMutableDictionary *page = FieldProviderPage(owner);
  if (tab.length) page[@"tab"] = tab;
  NSDictionary *superseded = page[@"queryPending"];
  if (superseded) ((void (^)(NSDictionary *))superseded[@"completion"])(@{@"shown" : @NO, @"reason" : @"notFocused"});
  NSString *query = NSUUID.UUID.UUIDString;
  __block void (^answer)(NSDictionary *) = [completion copy];
  void (^answerOnce)(NSDictionary *) = ^(NSDictionary *result) {
    void (^waiting)(NSDictionary *) = answer;
    answer = nil;
    if (waiting) waiting(result);
  };
  page[@"query"] = query;
  page[@"queryPending"] = @{
    @"view" : view,
    @"tab" : tab ?: @"",
    @"actingEpoch" : @([ArdiaActingTabs.shared epochOf:tab]),
    @"profile" : profile ?: @"",
    @"generation" : @(generation),
    @"deadline" : @(CACurrentMediaTime() + kFocusQuerySeconds),
    @"completion" : answerOnce,
  };
  __weak id weakOwner = owner;
  dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(kFocusQuerySeconds * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{
    NSMutableDictionary *waiting = weakOwner ? [FieldProviderPages() objectForKey:weakOwner] : nil;
    const BOOL unanswered = [waiting[@"query"] isEqualToString:query];
    if (unanswered) {
      [waiting removeObjectForKey:@"query"];
      [waiting removeObjectForKey:@"queryPending"];
    }
    if (!waiting) {
      os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel refused reason=tabGone via=menu field=-");
      answerOnce(@{@"shown" : @NO, @"reason" : @"tabGone"});
    } else if (unanswered) {
      answerOnce(@{@"shown" : @NO, @"reason" : @"notFocused"});
    }
  });
  ask(query);
}

+ (void)resetFieldProviderPage:(id)owner {
  NSMutableDictionary *page = FieldProviderPage(owner);
  page[@"navigation"] = @([page[@"navigation"] longLongValue] + 1);
  [page removeObjectForKey:@"focus"];
  [page removeObjectForKey:@"focusSeq"];
  [page[@"tokens"] removeAllObjects];
  NSDictionary *pending = page[@"queryPending"];
  [page removeObjectForKey:@"query"];
  [page removeObjectForKey:@"queryPending"];
  if (pending) ((void (^)(NSDictionary *))pending[@"completion"])(@{@"shown" : @NO, @"reason" : @"notFocused"});
}

+ (void)dropVerificationCodesOf:(id)owner frame:(NSString *)frame {
  NSMutableDictionary<NSString *, NSDictionary *> *tokens = [FieldProviderPages() objectForKey:owner][@"tokens"];
  if (!frame) return [tokens removeAllObjects];
  for (NSString *token in tokens.allKeys)
    if ([tokens[token][@"frame"] isEqualToString:frame]) [tokens removeObjectForKey:token];
}

+ (void)requestSystemPanelIn:(NSView *)page
                       owner:(id)owner
                         tab:(NSString *)tab
                     profile:(NSString *)profile
                       field:(NSString *)field
                  generation:(double)generation
                       epoch:(double)epoch
                  completion:(void (^)(NSDictionary *result))completion {
  void (^done)(NSDictionary *) = ^(NSDictionary *result) {
    NSString *reason = result[@"reason"];
    if (reason)
      os_log(OS_LOG_DEFAULT, "[ardiacore] system passwords panel refused reason=%{public}@ via=%{public}s field=%{public}@", reason, field ? "badge" : "menu",
             LoggedFieldKind(field));
    completion(result);
  };
  if (TabIsActing(tab) || ![ArdiaActingTabs.shared epoch:epoch isCurrentFor:tab]) return done(kPluginActing);
  NSDictionary *provider = FieldProviderFor(profile);
  if (!provider) return done(@{@"shown" : @NO, @"reason" : @"noProvider"});
  if ((field || generation >= 0) && generation != gFieldProviderGeneration) return done(@{@"shown" : @NO, @"reason" : @"stale"});
  NSMutableDictionary *state = FieldProviderPage(owner);
  if (tab.length) state[@"tab"] = tab;
  NSString *focus = state[@"focus"];
  if (!ProviderWants(provider, focus) || (field && ![field isEqualToString:focus])) return done(@{@"shown" : @NO, @"reason" : @"notFocused"});
  OpenSystemPanel(page, tab, done);
}

+ (NSDictionary *)offerVerificationCode:(NSString *)text owner:(id)owner frame:(NSString *)frame profile:(NSString *)profile generation:(double)generation {
  NSDictionary *provider = FieldProviderFor(profile);
  NSURL *url = VerificationSetupURL(text);
  NSURL *handler = VerificationCodeHandler(url);
  NSString *app = AppName(handler);
  if (!Flag(provider, @"codeSetup") || generation != gFieldProviderGeneration || !url || !handler || !app.length || !frame) return nil;
  NSMutableDictionary *page = FieldProviderPage(owner);
  NSMutableDictionary<NSString *, NSDictionary *> *tokens = page[@"tokens"];
  for (NSDictionary *offer in tokens.allValues)
    if ([offer[@"url"] isEqual:url]) return nil;
  if (tokens.count >= kVerificationCodesPerPage) return nil;
  NSString *token = NSUUID.UUID.UUIDString;
  tokens[token] = @{
    @"url" : url,
    @"frame" : frame,
    @"navigation" : page[@"navigation"],
    @"profile" : ardia_host::OriginalProfileName(profile ?: @""),
    @"generation" : @(generation),
    @"handler" : handler.path ?: @"",
  };
  return @{@"token" : token, @"app" : app};
}

+ (void)redeemVerificationCode:(NSString *)token
                         owner:(id)owner
                       profile:(NSString *)profile
                    generation:(double)generation
                    frameAlive:(BOOL (^)(NSString *frame))frameAlive
                    completion:(void (^)(NSDictionary *result))completion {
  NSMutableDictionary *page = FieldProviderPage(owner);
  NSDictionary *offer = token.length ? page[@"tokens"][token] : nil;
  if (offer) [page[@"tokens"] removeObjectForKey:token];
  NSDictionary *(^refuse)(NSString *) = ^(NSString *reason) { return @{@"opened" : @NO, @"reason" : reason}; };
  if (!offer) return completion(refuse(@"unknownToken"));
  if ((generation >= 0 && generation != gFieldProviderGeneration) || [offer[@"generation"] doubleValue] != gFieldProviderGeneration)
    return completion(refuse(@"stale"));
  if (![offer[@"navigation"] isEqual:page[@"navigation"]]) return completion(refuse(@"navigated"));
  if (![offer[@"profile"] isEqualToString:ardia_host::OriginalProfileName(profile ?: @"")] || !Flag(FieldProviderFor(profile), @"codeSetup"))
    return completion(refuse(@"noProvider"));
  if (!frameAlive(offer[@"frame"])) return completion(refuse(@"frameGone"));
  NSURL *url = offer[@"url"];
  NSURL *handler = VerificationCodeHandler(url);
  if (!handler || ![handler.path isEqualToString:offer[@"handler"]]) return completion(refuse(@"handlerChanged"));
  if (ArdiaLaunchConfig.shared.background) {
    NSLog(@"[ardiacore] verification code setup (background mode, not opened) handler=%@", AppName(handler));
    return completion(@{@"opened" : @YES});
  }
  NSWorkspaceOpenConfiguration *configuration = [NSWorkspaceOpenConfiguration configuration];
  configuration.activates = YES;
  [NSWorkspace.sharedWorkspace openURLs:@[ url ]
                   withApplicationAtURL:handler
                          configuration:configuration
                      completionHandler:^(NSRunningApplication *app, NSError *error) {
                        dispatch_async(dispatch_get_main_queue(), ^{
                          completion(app && !error ? @{@"opened" : @YES} : refuse(@"failed"));
                        });
                      }];
}

+ (BOOL)showSystemPanelForTab:(NSString *)tabId generation:(double)generation completion:(void (^)(NSDictionary *result))completion {
  ArdiaCoreTab *tab = ardia_host::TabWithAppTabId(tabId);
  ArdiaWebView *view = tab ? [ArdiaTabRegistry viewForTab:tab] : nil;
  if (!view || !tab.view) return NO;
  __weak ArdiaWebView *weakView = view;
  [ArdiaWebView querySystemPanelIn:tab.view
      owner:tab
      tab:tabId
      profile:view->_profile
      generation:generation
      ask:^(NSString *query) {
        [weakView callFrame:@"" kind:@"fieldFocusQuery" json:JSONText(@{@"query" : query})];
      }
      completion:^(NSDictionary *result) {
        NSString *reason = result[@"reason"];
        if (![reason isEqualToString:@"noProvider"] && ![reason isEqualToString:@"stale"]) {
          NSMutableDictionary *payload = [@{@"via" : @"menu", @"shown" : result[@"shown"] ?: @NO} mutableCopy];
          if (reason) payload[@"reason"] = reason;
          if (result[@"panel"]) payload[@"panel"] = result[@"panel"];
          [weakView emit:@"fieldProviderOpened" payload:payload];
        }
        completion(result);
      }];
  return YES;
}

+ (BOOL)showFieldProviderHint:(NSString *)label side:(NSString *)side tab:(NSString *)tabId {
  ArdiaCoreTab *tab = ardia_host::TabWithAppTabId(tabId);
  ArdiaWebView *view = tab ? [ArdiaTabRegistry viewForTab:tab] : nil;
  NSString *json = PanelHintJSON(label, side);
  if (!view || !json) return NO;
  [view pushFieldProviderHint:json];
  __weak ArdiaWebView *weakView = view;
  [ArdiaWebView whenSystemPanelCloses:^{ [weakView pushFieldProviderHint:@"false"]; }];
  return YES;
}

+ (nullable NSString *)fieldProviderHintJSON:(NSString *)label side:(NSString *)side {
  return PanelHintJSON(label, side);
}

+ (void)whenSystemPanelCloses:(void (^)(void))closed {
  WatchSystemPanelUntilClosed(closed);
}

+ (BOOL)setUpVerificationCode:(NSString *)token tab:(NSString *)tabId generation:(double)generation completion:(void (^)(NSDictionary *result))completion {
  ArdiaCoreTab *tab = ardia_host::TabWithAppTabId(tabId);
  ArdiaWebView *view = tab ? [ArdiaTabRegistry viewForTab:tab] : nil;
  if (!view) return NO;
  NSOrderedSet<NSString *> *frames = [ScriptFramesOf(tab) copy];
  [ArdiaWebView redeemVerificationCode:token
                                 owner:tab
                               profile:view->_profile
                            generation:generation
                            frameAlive:^BOOL(NSString *frame) { return [frames containsObject:frame]; }
                            completion:completion];
  return YES;
}

@end
