import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = (path) => readFileSync(new URL(path, import.meta.url), "utf8");

test("the New Tab button animates its hover fill on entry and hides it immediately on exit", () => {
  assert.match(source("../tabstrip/NewTabButton.tsx"), /icon="plus"[^\n]*instantHover/);
  assert.match(source("./Button.tsx"), /instant=\{!!active\} instantHide=\{!!props\.instantHover\}/);
  assert.match(source("./HoverFill.tsx"), /useHoverFill\(shown, instant, false, instantHide\)/);
  assert.match(source("./motion.ts"), /new Animated\.Value\(shown && instant \? 1 : 0\)/);
  assert.match(source("./motion.ts"), /instantHide && !shown/);
  assert.match(source("./motion.ts"), /shown \? hoverFade\.show : hoverFade\.hide/);
  assert.match(source("./motion.ts"), /value\.setValue\(shown \? 1 : 0\)/);
});
