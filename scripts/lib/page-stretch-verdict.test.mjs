import assert from "node:assert/strict";
import { test } from "node:test";
import { judgeRound } from "./page-stretch-verdict.mjs";

const limits = { holdMs: 100, postedPx: 150 };
const clean = { heldPx: -20, leftPx: 0, hit: "band", gapMs: 50, innerWheels: 5, innerScrolledPx: 150 };

test("a round that sprang back, took its click and moved the iframe by all it was sent is ok", () => {
  assert.deepEqual(judgeRound(clean, limits), { status: "ok" });
});

test("a page left stretched or a click that missed the drawn band fails", () => {
  const verdict = judgeRound({ ...clean, leftPx: -20, hit: "BODY" }, limits);
  assert.equal(verdict.status, "failed");
  assert.match(verdict.why, /stayed stretched by -20 px/);
  assert.match(verdict.why, /reached BODY/);
});

test("an iframe that lost part of its second scroll fails even when the page sprang back", () => {
  const verdict = judgeRound({ ...clean, innerScrolledPx: 120 }, limits);
  assert.equal(verdict.status, "failed");
  assert.match(verdict.why, /iframe scrolled 120 px of the 150 posted/);
});

test("a round whose second scroll came after the hold, never arrived, or followed no stretch is not exercised", () => {
  for (const measured of [
    { ...clean, gapMs: 101 },
    { ...clean, gapMs: -10 },
    { ...clean, gapMs: null },
    { ...clean, innerWheels: 0, innerScrolledPx: 0 },
    { ...clean, heldPx: -2 },
    { ...clean, heldPx: null },
  ]) {
    assert.equal(judgeRound({ ...measured, leftPx: -20, hit: "BODY" }, limits).status, "not-exercised", JSON.stringify(measured));
  }
});

test("the hold window itself still counts as exercised", () => {
  assert.equal(judgeRound({ ...clean, gapMs: 100 }, limits).status, "ok");
});
