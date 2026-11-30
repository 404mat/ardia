import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (file) => readFileSync(new URL(`../ios/${file}`, import.meta.url), "utf8");
const between = (text, start, end) => {
  const from = text.indexOf(start);
  assert.ok(from >= 0, `${start} is there`);
  const to = text.indexOf(end, from + start.length);
  assert.ok(to > from, `${end} follows ${start}`);
  return text.slice(from, to);
};

const providers = read("ArdiaWebView+FieldProviders.mm");
const actingGlue = read("ArdiaWebView+ActingTabs.mm");

test("the system panel sink refuses an acting tab, or a click older than its acting epoch, before anything else and again right before AppKit", () => {
  const sink = between(providers, "+ (void)requestSystemPanelIn:", "+ (NSDictionary *)offerVerificationCode:");
  const first = sink.indexOf("if (TabIsActing(tab) || ![ArdiaActingTabs.shared epoch:epoch isCurrentFor:tab]) return done(kPluginActing);");
  assert.ok(first > 0, "the acting and epoch check is the sink's first refusal");
  assert.ok(first < sink.indexOf("FieldProviderFor(profile)"));
  assert.match(sink, /OpenSystemPanel\(page, tab, done\);/);
  const open = between(providers, "void OpenSystemPanel(NSView *page, NSString *tab,", "@implementation ArdiaWebView (FieldProviders)");
  const check = open.indexOf("if (TabIsActing(tab)) return done(kPluginActing);");
  assert.ok(check > open.indexOf('reason" : @"throttled"'), "acting is checked again after every other refusal");
  assert.ok(check < open.indexOf("[NSApp sendAction:action to:target from:item]"), "and before AppKit is asked");
  assert.match(providers, /NSDictionary \*const kPluginActing = @\{@"shown" : @NO, @"reason" : @"pluginActing"\};/);
});

test("a panel request in flight or still on screen marks its tab busy, so a lease can't be granted over it", () => {
  const open = between(providers, "void OpenSystemPanel(NSView *page, NSString *tab,", "@implementation ArdiaWebView (FieldProviders)");
  assert.match(open, /const BOOL sent = target && \[NSApp sendAction:action to:target from:item\];\n  if \(sent\) NotePanelSent\(tab\);/);
  assert.match(open, /NotePanelSent\(tab\);\n    return done\(@\{@"shown" : @YES\}\);/, "background mode marks it too, so hidden-instance tests see it");
  const busy = between(providers, "BOOL SystemPanelBusyFor(NSString *tab) {", "@implementation ArdiaWebView (FieldProviders)");
  assert.match(busy, /CACurrentMediaTime\(\) - gPanelSentAt < kSystemPanelLastCheck \|\| SystemPanelWindowsOnScreen\(\) > 0/);
  const set = between(actingGlue, "+ (NSDictionary *)setActingTabs:", "+ (void)endActingSessionOfOwner:");
  assert.match(set, /if \(SystemPanelBusyFor\(tab\)\) \[busy addObject:tab\];/);
  assert.match(set, /withBusy\[@"busy"\] = busy;/);
});

test("the menu refuses an acting tab at once and carries the tab's epoch through the focus query", () => {
  const query = between(providers, "+ (void)querySystemPanelIn:", "+ (void)resetFieldProviderPage:");
  assert.ok(query.indexOf("if (TabIsActing(tab)) return completion(kPluginActing);") < query.indexOf("FieldProviderFor(profile)"));
  assert.match(query, /@"tab" : tab \?: @"",\n    @"actingEpoch" : @\(\[ArdiaActingTabs\.shared epochOf:tab\]\),/);
  const focus = between(providers, "+ (void)noteFieldFocus:", "+ (void)querySystemPanelIn:");
  assert.ok(focus.indexOf("if (![ArdiaActingTabs.shared epoch:epoch isCurrentFor:tab]) return;") < focus.indexOf('page[@"focusSeq"] = @(sequence);'), "a focus report from before an acting change is dropped");
  assert.match(focus, /tab:pending\[@"tab"\][\s\S]*epoch:\[pending\[@"actingEpoch"\] doubleValue\]/);
  assert.match(between(providers, "+ (BOOL)showSystemPanelForTab:", "+ (BOOL)showFieldProviderHint:"), /owner:tab\n      tab:tabId\n/);
});

test("entering or leaving the acting set ends pending menu queries by tab id, parked and moving tabs included, and pushes acting to every frame", () => {
  const announce = between(actingGlue, "void AnnounceActingChanges(", "@implementation ArdiaWebView (ActingTabs)");
  assert.match(announce, /for \(NSString \*tab in moved\) \{\n    \[ArdiaWebView endFieldProviderQueriesOfTab:tab\];[\s\S]*pushFieldProvider\];\n    if \(changed\) changed\(tab\);/);
  const ending = between(providers, "+ (void)endFieldProviderQueriesOfTab:", "+ (NSDictionary<NSString *, NSNumber *> *)systemPanelAvailability");
  assert.match(ending, /for \(NSMutableDictionary \*page in \[FieldProviderPages\(\)\.objectEnumerator allObjects\]\)/, "every page is swept, not only a live tab's");
  assert.match(ending, /if \(!\[page\[@"tab"\] isEqualToString:tab\]\) continue;/);
  assert.match(ending, /removeObjectForKey:@"focus"\][\s\S]*removeObjectForKey:@"queryPending"\][\s\S]*completion\(kPluginActing\)/);
  for (const [start, end] of [
    ["+ (void)noteFieldFocus:", "+ (void)querySystemPanelIn:"],
    ["+ (void)querySystemPanelIn:", "+ (void)resetFieldProviderPage:"],
    ["+ (void)requestSystemPanelIn:", "+ (NSDictionary *)offerVerificationCode:"],
  ])
    assert.match(between(providers, start, end), /if \(tab\.length\) (page|state)\[@"tab"\] = tab;/, `${start} records its tab id on the page`);
  for (const name of ["setActingTabs:", "claimActingOwner:", "endActingSessionOfOwner:"])
    assert.match(between(actingGlue, `+ (${name.startsWith("set") ? "NSDictionary *" : "void"})${name}`, "@end"), /AnnounceActingChanges\(moved, changed\);/, name);
  const state = between(actingGlue, "NSDictionary *FieldProviderStateFor(", "NSString *FieldProviderJSON(");
  assert.match(state, /state\[@"acting"\] = @YES;/);
  assert.match(state, /state\[@"actingEpoch"\] = @\(epoch\);/);
});

test("Chromium pages get the tab's acting state on hello, peek hello and every push, and send their epoch back", () => {
  const messages = read("ArdiaWebView+PageMessages.mm");
  assert.match(messages, /config\[@"fieldProvider"\] = FieldProviderStateFor\(profile, ardia_host::AppTabIdOf\(to\)\) \?: @NO;/);
  assert.match(messages, /FieldProviderJSON\(_profile, ardia_host::AppTabIdOf\(tab\)\)/);
  assert.match(messages, /NSString \*state = FieldProviderJSON\(_profile, ardia_host::AppTabIdOf\(_tab\)\);/);
  assert.doesNotMatch(messages, /FieldProviderFor\(profile\) \?: @NO/);
  const badge = between(messages, '[kind isEqualToString:@"fieldProvider"] && dict', '[kind isEqualToString:@"verificationCode"]');
  assert.match(badge, /tab:ardia_host::AppTabIdOf\(tab\)[\s\S]*epoch:epoch/);
  const focus = between(messages, '[kind isEqualToString:@"fieldFocus"] && main && dict', '[kind isEqualToString:@"fieldProviderHint"]');
  assert.match(focus, /if \(!ArdiaActingEpochFrom\(dict\[@"actingEpoch"\], &epoch\)\) return;/);
  assert.match(badge, /if \(!ArdiaActingEpochFrom\(dict\[@"actingEpoch"\], &epoch\)\) epoch = -1;/);
  assert.match(focus, /tab:ardia_host::AppTabIdOf\(tab\)\]/);
});

test("WebKit tabs route the badge, the menu and focus through the same sink with their tab id and epoch", () => {
  const webkit = read("WebKitTab+FieldProviders.swift");
  assert.match(webkit, /static func actingEpoch\(_ dict: \[String: Any\]\?\) -> Double\? \{\n    ArdiaWebView\.actingEpoch\(from: dict\?\["actingEpoch"\]\)\?\.doubleValue/, "WebKit parses epochs with the same exact check as Chromium");
  assert.match(webkit, /requestSystemPanel\(\n        in: view, owner: view, tab: transferKey, profile: profile, field: field, generation: generation, epoch: Self\.actingEpoch\(dict\) \?\? -1/);
  assert.match(webkit, /querySystemPanel\(in: view, owner: view, tab: transferKey,/);
  assert.match(webkit, /noteFieldFocus\(\n        dict\?\["field"\] as\? String, sequence: sequence, generation: generation, epoch: epoch, query: dict\?\["query"\] as\? String, owner: view, tab: transferKey\)/);
  assert.match(webkit, /ArdiaWebView\.fieldProvider\(profile: profile, tab: transferKey\)/);
  assert.match(webkit, /func actingChanged\(\) \{\n    pushFieldProvider\(\)/);
  const tab = read("WebKitTab.swift");
  assert.match(tab, /defer \{ if !parked, let key = transferKey \{ ArdiaWebView\.forgetActingTab\(key\) \} \}/, "a closed WebKit tab frees its epoch, a parked one keeps it");
  assert.match(tab, /park\(view, key: key\) \{\n        parked = true\n        return/);
  assert.match(read("ArdiaWebView+Transfer.mm"), /ForgetActingTab\(ardia_host::AppTabIdOf\(tab\)\);\n  \[self tabWillClose:tab\];/, "a closed Chromium tab frees its epoch");
});

test("each passwords module owns the acting set by its own native token: it claims it on create, writes only while it's the newest, and its teardown ends only its own tabs", () => {
  const module = read("PasswordsModule.swift");
  assert.match(module, /private let actingOwner = ArdiaWebView\.newActingOwner\(\)/);
  assert.match(module, /Self\.calls\.function\(owner: actingOwner\)/, "the module's calls carry its token, not anything JavaScript sends");
  assert.match(module, /OnCreate \{ \[actingOwner\] in\n      Self\.onMain \{ ArdiaWebView\.claimActingOwner\(actingOwner, changed: Self\.actingChanged\) \}/);
  assert.match(module, /OnDestroy \{ \[actingOwner\] in\n      Self\.onMain \{ ArdiaWebView\.endActingSession\(owner: actingOwner, changed: Self\.actingChanged\) \}/);
  assert.match(module, /ArdiaWebView\.setActingTabs\(\n          args\.values\["tabs"\], revision: args\.values\["generation"\], session: args\.values\["session"\], owner: args\.owner, changed: PasswordsModule\.actingChanged\)\)/);
  const call = read("EngineCall.swift");
  assert.match(call, /try handler\(try CallArgs\(profile: profile, json: args, owner: owner\), CallReply\(promise: promise\)\)/);
  const tabs = read("ArdiaActingTabs.mm");
  assert.match(tabs, /return owner != 0 && owner > _endedOwner && owner >= _owner;/);
  assert.match(between(tabs, "- (NSSet<NSString *> *)endSessionOfOwner:", "- (void)forgetTab:"), /if \(owner == 0 \|\| owner != _owner\) return \[NSSet set\];/);
  assert.match(tabs, /return @\{@"applied" : @YES, @"generation" : @\(_revision\)\};/);
  assert.match(tabs, /return std::isfinite\(epoch\) && epoch >= 0 && epoch == \[self epochOf:tab\];/, "only the exact issued epoch is current");
  assert.doesNotMatch(read("ArdiaWebView.h"), /tabIsActing/);
});
