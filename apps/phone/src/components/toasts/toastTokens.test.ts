import assert from "node:assert/strict";
import { test } from "node:test";
import { compositeOver, inkChannels, luminanceContrast, plateLuminance, READABLE_GLYPH } from "../../lib/readableInk.ts";
import { toastTileInk } from "./toastTokens.ts";

const luminance = (color: string) => {
  const [red, green, blue] = inkChannels(color);
  return plateLuminance(red, green, blue);
};

const contrast = (ink: string, under: string) => luminanceContrast(luminance(compositeOver(ink, under)), luminance(under));

test("the warning tile's glyph reads at 3:1 on its amber", () => {
  assert.ok(contrast(toastTileInk.warningGlyph, toastTileInk.warning) >= READABLE_GLYPH);
});
