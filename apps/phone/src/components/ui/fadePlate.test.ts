import assert from "node:assert/strict";
import { test } from "node:test";
import { nativePlateShown, plateLatchAfter, plateLatchAfterFade } from "./fadePlate.ts";

test("a card hidden before its entry fade lands keeps its glass until the hide fade lands", () => {
  let latched = false;
  latched = plateLatchAfter(latched, true);
  assert.equal(nativePlateShown(true, latched), true);
  latched = plateLatchAfter(latched, false);
  assert.equal(nativePlateShown(false, latched), true);
  latched = plateLatchAfterFade(false);
  assert.equal(nativePlateShown(false, plateLatchAfter(latched, false)), false);
});

test("a card mounted hidden draws no glass, and one mounted shown draws it at once", () => {
  assert.equal(nativePlateShown(false, plateLatchAfter(false, false)), false);
  assert.equal(nativePlateShown(true, plateLatchAfter(false, true)), true);
});
