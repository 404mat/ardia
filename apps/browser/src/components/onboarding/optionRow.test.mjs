import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("./Parts.tsx", import.meta.url), "utf8");

test("onboarding image options scroll horizontally within the row", () => {
  assert.match(source, /const hasImages = options\.some\(\(o\) => !!o\.image\);/);
  assert.match(source, /<ScrollView horizontal showsHorizontalScrollIndicator=\{false\} style=\{\{ maxWidth: "70%", flexShrink: 1 \}\}>/);
});
