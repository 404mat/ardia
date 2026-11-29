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
  const last = sink.indexOf("if (TabIsActing(tab)) return done(kPluginActing);\n  OpenSystemPanel(page, done);");
  assert.ok(last > first, "acting is checked again immediately before the AppKit action");
  assert.match(providers, /NSDictionary \*const kPluginActing = @\{@"shown" : @NO, @"reason" : @"pluginActing"\};/);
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

test("entering or leaving the acting set ends pending menu queries, forgets focus and pushes acting to every frame", () => {
  const changed = between(actingGlue, "+ (void)actingChangedForTab:", "+ (NSDictionary *)setActingTabs:");
  assert.match(changed, /\[ArdiaWebView actingChangedForOwner:tab\];\n  \[\[ArdiaTabRegistry viewForTab:tab\] pushFieldProvider\];/);
  const owner = between(providers, "+ (void)actingChangedForOwner:", "+ (NSDictionary<NSString *, NSNumber *> *)systemPanelAvailability");
  assert.match(owner, /removeObjectForKey:@"focus"\][\s\S]*removeObjectForKey:@"queryPending"\][\s\S]*pending\[@"completion"\]\)\(kPluginActing\)/);
  const set = between(actingGlue, "+ (NSDictionary *)setActingTabs:", "+ (BOOL)tabIsActing:");
  assert.match(set, /for \(NSString \*tab in moved\) \{\n    \[ArdiaWebView actingChangedForTab:tab\];\n    if \(changed\) changed\(tab\);/);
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
  assert.match(focus, /if \(dict\[@"actingEpoch"\] && !Finite\(dict, @"actingEpoch", &epoch\)\) return;/);
  assert.match(focus, /tab:ardia_host::AppTabIdOf\(tab\)\]/);
});

test("WebKit tabs route the badge, the menu and focus through the same sink with their tab id and epoch", () => {
  const webkit = read("WebKitTab+FieldProviders.swift");
  assert.match(webkit, /requestSystemPanel\(\n        in: view, owner: view, tab: transferKey, profile: profile, field: field, generation: generation, epoch: Self\.actingEpoch\(dict\) \?\? -1/);
  assert.match(webkit, /querySystemPanel\(in: view, owner: view, tab: transferKey,/);
  assert.match(webkit, /noteFieldFocus\(\n        dict\?\["field"\] as\? String, sequence: sequence, generation: generation, epoch: epoch, query: dict\?\["query"\] as\? String, owner: view, tab: transferKey\)/);
  assert.match(webkit, /ArdiaWebView\.fieldProvider\(profile: profile, tab: transferKey\)/);
  assert.match(webkit, /func actingChanged\(\) \{\n    guard let view = webView else \{ return \}\n    ArdiaWebView\.actingChanged\(owner: view\)\n    pushFieldProvider\(\)/);
});

test("the passwords module applies acting tabs for both engines, acknowledges the revision and ends the session with the bridge", () => {
  const module = read("PasswordsModule.swift");
  assert.match(module, /setActingTabs: \{ args, reply in\n      reply\.ok\(\n        ArdiaWebView\.setActingTabs\(args\.values\["tabs"\], revision: args\.values\["generation"\], session: args\.values\["session"\]\) \{ tab in\n          WebKitHub\.shared\.transfers\.liveTab\(tab\)\?\.actingChanged\(\)/);
  assert.match(module, /OnDestroy \{[\s\S]*ArdiaWebView\.endActingSession/);
  assert.match(read("ArdiaActingTabs.mm"), /return @\{@"applied" : @YES, @"generation" : @\(_revision\)\};/);
});
