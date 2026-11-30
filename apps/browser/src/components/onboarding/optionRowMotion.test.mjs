import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("./Parts.tsx", import.meta.url), "utf8");
const segment = source.slice(source.indexOf("function Segment("), source.indexOf("const TILE_CHECK_INSET"));

test("onboarding option rows use the shared sliding thumb", () => {
  assert.match(source, /useSlidingThumb\(String\(value\)\)/);
  assert.match(source, /<SlidingThumb x=\{thumb\.x\} width=\{thumb\.width\}/);
  assert.match(source, /onLayout=\{\(e\) => thumb\.measure\(String\(o\.value\), e\)\}/);
});

test("onboarding option segments measure in the shared row coordinate space", () => {
  assert.match(segment, /<View\b(?=[^>]*\bonLayout=\{onLayout\})[^>]*>/);
  const pressable = segment.match(/<Pressable\b([^>]*)>/);
  assert.ok(pressable);
  assert.doesNotMatch(pressable[1], /\bonLayout=/);
});
