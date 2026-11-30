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
