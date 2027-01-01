import assert from "node:assert/strict";
import { test } from "node:test";
import { formatFeedbackOs } from "./feedback-os.ts";

test("formatFeedbackOs preserves full OS labels, prefixes legacy macOS versions, and falls back when empty", () => {
  assert.equal(formatFeedbackOs(""), "–");
  assert.equal(formatFeedbackOs("26.1"), "macOS 26.1");
  assert.equal(formatFeedbackOs("macOS 26.1"), "macOS 26.1");
  assert.equal(formatFeedbackOs("Linux (Ubuntu 24.04.1 LTS)"), "Linux (Ubuntu 24.04.1 LTS)");
  assert.equal(formatFeedbackOs("Windows 11 24H2"), "Windows 11 24H2");
});
