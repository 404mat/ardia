import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("the New Tab button clears its hover fill immediately after pointer exit", () => {
  assert.match(source("../tabstrip/NewTabButton.tsx"), /icon="plus"[^\n]*instantHide/);
  assert.match(source("./HoverFill.tsx"), /useHoverFill\(shown, instant, false, instantHide\)/);
  assert.match(source("./motion.ts"), /instantHide && !shown/);
});
