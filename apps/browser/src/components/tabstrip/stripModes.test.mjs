import assert from "node:assert/strict";
import { test } from "node:test";
const { layoutStrip, foldedSleepers, fewestFolds, EVEN_LIMITS, stripRoom } = await import("./stripGroups.ts");
const { outOfView, playingAtEdges, wholeTabOffset, inheritClosedSlot } = await import("./stripModes.ts");
const { COMPACT_CHIP, EVEN_CHIP_MAX, EVEN_CHIP_MIN, GAP, NEW_TAB_ROOM } = await import("./tokens.ts");

const tab = (id) => ({ kind: "tab", id, group: null });
const tabs = (n) => Array.from({ length: n }, (_, i) => tab(`t${i}`));
const measured = (folded = new Set()) => ({ groupChip: () => undefined, folderChip: () => undefined, needsTitle: (id) => !folded.has(id) });
const even = (entries, active, page, folded = new Set()) => layoutStrip(entries, active, page, measured(folded), null, undefined, active, EVEN_CHIP_MIN, EVEN_CHIP_MIN, COMPACT_CHIP, null, EVEN_LIMITS);

test("every tab gets one width, the active tab included, capped at 200 pt", () => {
  const strip = even(tabs(3), "t1", 1440);
  for (const id of ["t0", "t1", "t2"]) assert.equal(strip.tabWidth(id), EVEN_CHIP_MAX);
  const ten = even(tabs(10), "t4", 1440);
  const w = ten.tabWidth("t0");
  assert.ok(w > EVEN_CHIP_MIN && w < EVEN_CHIP_MAX);
  for (let i = 0; i < 10; i++) assert.equal(ten.tabWidth(`t${i}`), w);
  assert.ok(ten.tabsEnd <= stripRoom(1440));
});

test("switching the active tab moves nothing", () => {
  const a = even(tabs(12), "t2", 1300);
  const b = even(tabs(12), "t9", 1300);
  for (let i = 0; i < 12; i++) assert.deepEqual(a.spanOf(`t${i}`), b.spanOf(`t${i}`));
});

test("past the floor tabs stay at 120 pt and the strip scrolls instead of shrinking", () => {
  for (const n of [40, 200, 500]) {
    const strip = even(tabs(n), "t0", 1440);
    assert.equal(strip.tabWidth("t1"), EVEN_CHIP_MIN);
    assert.equal(strip.tabsEnd, n * EVEN_CHIP_MIN + (n - 1) * GAP);
  }
});

test("sleepers fold to their icon, longest idle first, only as many as the row needs", () => {
  const entries = tabs(10);
  const sleepers = ["t7", "t3", "t5"];
  const page = 10 * (EVEN_CHIP_MIN + GAP) + NEW_TAB_ROOM - 40;
  const folded = foldedSleepers(entries, "t0", page, measured(), null, sleepers);
  assert.deepEqual([...folded], ["t7"]);
  const strip = even(entries, "t0", page, folded);
  assert.equal(strip.tabWidth("t7"), COMPACT_CHIP);
  assert.ok(strip.tabWidth("t3") >= EVEN_CHIP_MIN);
  assert.ok(strip.tabsEnd <= stripRoom(page));
  assert.deepEqual([...foldedSleepers(entries, "t0", 1600, measured(), null, sleepers)], []);
  assert.deepEqual([...foldedSleepers(tabs(60), "t0", 1440, measured(), null, sleepers)], sleepers);
});

test("the active tab never folds, even when it slept longest", () => {
  const folded = foldedSleepers(tabs(30), "t7", 1440, measured(), null, ["t7", "t3"]);
  assert.ok(!folded.has("t7"));
  assert.ok(folded.has("t3"));
});

test("the fewest folds are found by search, not by trying every count", () => {
  let calls = 0;
  const order = Array.from({ length: 500 }, (_, i) => `s${i}`);
  const folded = fewestFolds(order, (set) => (calls++, set.size >= 321));
  assert.equal(folded.size, 321);
  assert.ok(calls <= 12, `${calls} layouts`);
});

test("closing in a row: the tab sliding into the closed slot takes its width, so its × stays under the pointer", () => {
  const before = ["a", "b", "c", "d"];
  const folded = new Set(["c"]);
  const after = inheritClosedSlot(before, ["a", "c", "d"], folded);
  assert.ok(!after.has("c"));
  const foldedClosed = new Set(["c"]);
  assert.equal(inheritClosedSlot(before, ["a", "b", "d"], foldedClosed), foldedClosed, "closing a folded tab unfolds nothing");
  const unchanged = new Set(["d"]);
  assert.equal(inheritClosedSlot(["a", "b", "c", "d"], ["a", "c", "d"], unchanged), unchanged);
  const atEnd = inheritClosedSlot(["a", "b", "c"], ["a", "b"], new Set(["b"]));
  assert.ok(!atEnd.has("b"), "at the end of the row the tab before it unfolds into the slot");
  const entries = ["a", "c", "d"].map(tab);
  const width = 150;
  const held = { chip: COMPACT_CHIP, titled: width, selected: width };
  const run = layoutStrip(entries, "a", 1000, measured(after), null, held, "a", EVEN_CHIP_MIN, EVEN_CHIP_MIN, COMPACT_CHIP, null, EVEN_LIMITS);
  const closedB = layoutStrip(["a", "b", "c", "d"].map(tab), "a", 1000, measured(new Set()), null, held, "a", EVEN_CHIP_MIN, EVEN_CHIP_MIN, COMPACT_CHIP, null, EVEN_LIMITS);
  const xOf = (span) => span[0] + span[1];
  assert.equal(xOf(run.spanOf("c")), xOf(closedB.spanOf("b")));
});

test("the count says how many tabs are out of view on each side", () => {
  const slots = Array.from({ length: 20 }, (_, i) => ({ tabIds: [`t${i}`], left: i * 124, width: 120 }));
  assert.deepEqual(outOfView(slots, { left: 0, right: 1240 }, () => null), { left: 0, right: 10 });
  assert.deepEqual(outOfView(slots, { left: 620, right: 1860 }, () => null), { left: 5, right: 5 });
  const group = [{ tabIds: ["a", "b", "c"], left: 0, width: 400 }];
  const spans = { a: [10, 120], b: [134, 120], c: [258, 120] };
  assert.deepEqual(outOfView(group, { left: 0, right: 300 }, (id) => spans[id]), { left: 0, right: 1 });
});

test("an off-screen playing tab shows on the edge it is past", () => {
  const slots = Array.from({ length: 30 }, (_, i) => ({ tabIds: [`t${i}`], left: i * 124, width: 120 }));
  assert.deepEqual(playingAtEdges(slots, { left: 1240, right: 2480 }, new Set(["t2", "t25"])), { left: "t2", right: "t25" });
  assert.deepEqual(playingAtEdges(slots, { left: 1240, right: 2480 }, new Set(["t12"])), { left: null, right: null });
  assert.deepEqual(playingAtEdges(slots, { left: 0, right: 1240 }, new Set()), { left: null, right: null });
});

test("a scroll settles on a whole tab, except at either end", () => {
  const lefts = [0, 124, 248, 372];
  assert.equal(wholeTabOffset(lefts, 140, 400), 124);
  assert.equal(wholeTabOffset(lefts, 200, 400), 248);
  assert.equal(wholeTabOffset(lefts, 0, 400), 0);
  assert.equal(wholeTabOffset(lefts, 400, 400), 400);
});

test("even widths round down, so rounding never folds a sleeper the row has room for", () => {
  const entries = tabs(20);
  const sleepers = ["t5", "t9"];
  for (let page = 2540; page <= 2600; page += 1) {
    const plain = even(entries, "t0", page);
    if (20 * EVEN_CHIP_MIN + 19 * GAP > stripRoom(page)) continue;
    assert.ok(plain.tabsEnd <= stripRoom(page), `${page} pt: ${plain.tabsEnd} over ${stripRoom(page)}`);
    assert.deepEqual([...foldedSleepers(entries, "t0", page, measured(), null, sleepers)], [], `${page} pt folded a sleeper`);
  }
});
