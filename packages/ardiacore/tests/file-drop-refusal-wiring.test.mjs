import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const read = (path) => readFileSync(new URL(path, import.meta.url), "utf8");
const input = read("../ios/ArdiaWebView+RevealInput.mm");
const header = read("../ios/ArdiaWebView.h");

const body = (source, start) => {
  const from = source.indexOf(start);
  assert.ok(from >= 0, `${start} exists`);
  return source.slice(from, source.indexOf("\n}\n", from) + 3);
};

test("a page says how its drag types stand through one read-only property", () => {
  assert.match(header, /@property \(nonatomic, readonly, copy\) NSString \*dropRefusalPage;/);
  assert.match(input, /- \(NSString \*\)dropRefusalPage \{/);
});

test("dropRefusalPage reads the state acceptDropsIfShown decides from, in the order the refusal is explained", () => {
  const read = body(input, "- (NSString *)dropRefusalPage {");
  const order = [
    "if (AnyRegisteredDragTypes(self)) return @\"page_registered\";",
    "if (!_visible) return @\"page_stripped_visible_off\";",
    "if (!_standalone && [ArdiaWebView revealGapIn:self.window]) return @\"page_stripped_reveal_gap\";",
    "return @\"page_stripped_other\";",
  ].map((line) => read.indexOf(line));
  assert.ok(order.every((at) => at > 0), "each of the four pages words is returned");
  assert.deepEqual([...order].sort((a, b) => a - b), order, "registered first, then the visible flag, then the reveal gap, then the rest");
  const accept = body(input, "- (void)acceptDropsIfShown {");
  assert.match(accept, /const BOOL accept = _visible && \(_standalone \|\| !\[ArdiaWebView revealGapIn:self\.window\]\);/, "the same inputs acceptDropsIfShown strips the types on");
});

test("the read never registers or unregisters a drag type, and only looks at registeredDraggedTypes", () => {
  const read = body(input, "- (NSString *)dropRefusalPage {") + body(input, "static BOOL AnyRegisteredDragTypes(NSView *root) {");
  for (const forbidden of ["AcceptDrops", "acceptDropsIfShown", "registerForDraggedTypes", "unregisterDraggedTypes"]) {
    assert.ok(!read.includes(forbidden), `the read only reads: ${forbidden}`);
  }
  assert.match(read, /root\.registeredDraggedTypes\.count/);
  assert.match(read, /for \(NSView \*sub in root\.subviews\)/, "the whole subtree is looked through");
});

const page = read("../ios/ArdiaWebView.mm");
const internal = read("../ios/ArdiaWebViewInternal.h");

test("a page's views changing whether they take drags is counted once, and only when something changed", () => {
  const flip = body(page, "static NSUInteger FlipDragTypes(NSView *root, BOOL accept) {");
  assert.match(flip, /if \(accept && held\) \{\s*objc_setAssociatedObject\(root, &kDropTypesKey, nil, OBJC_ASSOCIATION_RETAIN_NONATOMIC\);\s*\[root registerForDraggedTypes:held\];\s*flipped\+\+;\s*\} else if \(!accept && !held && root\.registeredDraggedTypes\.count\) \{\s*objc_setAssociatedObject\(root, &kDropTypesKey, root\.registeredDraggedTypes, OBJC_ASSOCIATION_RETAIN_NONATOMIC\);\s*\[root unregisterDraggedTypes\];\s*flipped\+\+;\s*\}/, "the same registrations as before, each counted where it happens");
  assert.match(flip, /for \(NSView \*sub in root\.subviews\) flipped \+= FlipDragTypes\(sub, accept\);/);
  const note = body(page, "static void NoteDragTypesFlipped(NSUInteger flipped, BOOL accept) {");
  assert.ok(note.indexOf("if (!flipped) return;") > 0 && note.indexOf("if (!flipped) return;") < note.indexOf("emit:"), "a call that changed nothing sends nothing");
  assert.match(note, /\[ArdiaEvents emit:@"engine\.pageDropTypesChanged" data:\[ArdiaConsentStamp\.begin onto:@\{@"change" : accept \? @"reregistered" : @"unregistered"\}\]\];/, "the change is one of two words, stamped with the consent epoch");
  assert.doesNotMatch(note, /@"url"|@"origin"|@"title"|tabId|browserId/, "nothing about the page goes with it");
  assert.match(body(page, "void AcceptDrops(NSView *root, BOOL accept) {"), /NoteDragTypesFlipped\(FlipDragTypes\(root, accept\), accept\);/);
  assert.match(body(page, "void AcceptDropsInViews(NSArray<NSView *> *roots, BOOL accept) {"), /for \(NSView \*root in roots\) flipped \+= FlipDragTypes\(root, accept\);\s*NoteDragTypesFlipped\(flipped, accept\);/, "the views of one page are counted together");
  assert.match(internal, /void AcceptDropsInViews\(NSArray<NSView \*> \*roots, BOOL accept\);/);
});

test("acceptDropsIfShown counts the page's views together, so a page with several views is one change", () => {
  const accept = body(input, "- (void)acceptDropsIfShown {");
  assert.match(accept, /AcceptDropsInViews\(self\.subviews, accept\);/);
  assert.doesNotMatch(accept, /for \(NSView \*sub in self\.subviews\) AcceptDrops/, "one event per view would count a page several times");
});
