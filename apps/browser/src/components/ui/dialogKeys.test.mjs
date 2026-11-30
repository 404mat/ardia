import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";

const source = readFileSync(new URL("./Dialog.tsx", import.meta.url), "utf8");

test("dialog key handling leaves Tab navigation to native focus handling", () => {
  const registeredKeys = /const DIALOG_KEYS = (\[[^\n]+\]);/.exec(source)?.[1];
  assert.ok(registeredKeys);
  assert.deepEqual([...registeredKeys.matchAll(/key: "([^"]+)"/g)].map(([, key]) => key), ["Escape", "Enter"]);
});
