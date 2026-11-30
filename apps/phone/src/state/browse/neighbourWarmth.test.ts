import assert from "node:assert/strict";
import { test } from "node:test";
import { leadFrom, neighboursToWarm } from "./neighbourWarmth.ts";

const tabs = new Map([
  ["a", { id: "a", url: "https://a.example/", isPrivate: false }],
  ["b", { id: "b", url: "https://b.example/", isPrivate: false }],
  ["c", { id: "c", url: "https://c.example/", isPrivate: false }],
  ["d", { id: "d", url: "https://d.example/", isPrivate: false }],
  ["p", { id: "p", url: "https://p.example/", isPrivate: true }],
  ["s", { id: "s", url: "ardia://start", isPrivate: false }],
]);
const tabOf = (id: string) => tabs.get(id) ?? null;
const web = (url: string) => url.startsWith("https://");

test("the tabs one step left and right of the shown tab are warmed", () => {
  assert.deepEqual(neighboursToWarm(["a", "b", "c"], "b", tabOf, web), ["a", "c"]);
});

test("an end of the swipe order has one neighbour", () => {
  assert.deepEqual(neighboursToWarm(["a", "b", "c"], "a", tabOf, web), ["b"]);
  assert.deepEqual(neighboursToWarm(["a", "b", "c"], "c", tabOf, web), ["b"]);
});

test("private tabs, pages that aren't on the web and closed tabs are never warmed", () => {
  assert.deepEqual(neighboursToWarm(["p", "b", "s"], "b", tabOf, web), []);
  assert.deepEqual(neighboursToWarm(["gone", "b", "c"], "b", tabOf, web), ["c"]);
});

test("a shown tab missing from the swipe order warms nothing", () => {
  assert.deepEqual(neighboursToWarm(["a", "c"], "b", tabOf, web), []);
});

test("after a swipe the tab two steps on in the same direction is loaded too, so the next swipe lands on a loaded page", () => {
  assert.deepEqual(neighboursToWarm(["a", "b", "c", "d"], "b", tabOf, web, 1), ["c", "a", "d"]);
  assert.deepEqual(neighboursToWarm(["a", "b", "c", "d"], "c", tabOf, web, -1), ["b", "d", "a"]);
  assert.deepEqual(neighboursToWarm(["a", "b", "c"], "c", tabOf, web, 1), ["b"]);
});

test("the lead is the direction of a one-step move in swipe order, and none for a jump or a first page", () => {
  assert.equal(leadFrom(["a", "b", "c"], "a", "b"), 1);
  assert.equal(leadFrom(["a", "b", "c"], "c", "b"), -1);
  assert.equal(leadFrom(["a", "b", "c"], "a", "c"), 0);
  assert.equal(leadFrom(["a", "b", "c"], null, "b"), 0);
  assert.equal(leadFrom(["a", "b", "c"], "b", "b"), 0);
});
