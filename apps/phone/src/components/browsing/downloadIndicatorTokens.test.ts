import assert from "node:assert/strict";
import { test } from "node:test";
import { inkChannels, inkContrastOnPlate, luminanceContrast, plateLuminance, READABLE_GLYPH, READABLE_TEXT } from "../../lib/readableInk.ts";
import { downloadOutcomeInk } from "./downloadIndicatorTokens.ts";

const luminance = (color: string) => {
  const [red, green, blue] = inkChannels(color);
  return plateLuminance(red, green, blue);
};

const contrast = (one: string, other: string) => luminanceContrast(luminance(one), luminance(other));

const LIGHT_BARS = ["#FFFFFF", "#F2F2F7"];

test("the check's tick and the warning's mark read at 4.5:1 on their own fill on either bar shade", () => {
  for (const shade of ["light", "dark"] as const) {
    assert.ok(contrast(downloadOutcomeInk.check[shade].glyph, downloadOutcomeInk.check[shade].fill) >= READABLE_TEXT, `check ${shade}`);
    assert.ok(contrast(downloadOutcomeInk.warning[shade].glyph, downloadOutcomeInk.warning[shade].fill) >= READABLE_TEXT, `warning ${shade}`);
  }
});

test("each shape stands off its bar at 3:1: on a dark bar by its fill, on a light bar by the green fill or the amber square's edge", () => {
  assert.ok(inkContrastOnPlate(downloadOutcomeInk.check.dark.fill, true) >= READABLE_GLYPH);
  assert.ok(inkContrastOnPlate(downloadOutcomeInk.warning.dark.fill, true) >= READABLE_GLYPH);
  for (const bar of LIGHT_BARS) {
    assert.ok(contrast(downloadOutcomeInk.check.light.fill, bar) >= READABLE_GLYPH, bar);
    assert.ok(contrast(downloadOutcomeInk.warning.light.edge, bar) >= READABLE_GLYPH, bar);
  }
});
