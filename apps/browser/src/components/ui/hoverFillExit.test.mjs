import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("the New Tab button changes its hover fill immediately on entry and exit", () => {
  assert.match(source("../tabstrip/NewTabButton.tsx"), /icon="plus"[^\n]*instantHover/);
  assert.match(source("./Button.tsx"), /instant=\{!!active \|\| !!props\.instantHover\}/);
  assert.match(source("./HoverFill.tsx"), /useHoverFill\(shown, instant\)/);
  assert.match(source("./motion.ts"), /if \(instant \|\| reduceMotion\(\) !== false\)/);
  assert.match(source("./motion.ts"), /value\.setValue\(shown \? 1 : 0\)/);
});
