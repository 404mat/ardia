import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("./Parts.tsx", import.meta.url), "utf8");

test("onboarding option rows use the shared sliding thumb", () => {
  assert.match(source, /useSlidingThumb\(String\(value\)\)/);
  assert.match(source, /<SlidingThumb x=\{thumb\.x\} width=\{thumb\.width\}/);
  assert.match(source, /onLayout=\{\(e\) => thumb\.measure\(String\(o\.value\), e\)\}/);
});
