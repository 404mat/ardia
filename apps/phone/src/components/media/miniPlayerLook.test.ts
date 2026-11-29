import assert from "node:assert/strict";
import { test } from "node:test";
import { concentricArtCorners, isOutlinedMiniPlayerGlyph, MINI_PLAYER_GLYPH, miniPlayerDark, miniPlayerGlyph, miniPlayerGlyphStroke } from "./miniPlayerLook.ts";

const OUTLINED = ["gobackward.15", "goforward.15", "goforward.30", "pip.enter", "pip.exit", "xmark"];

test("every outlined mini player glyph draws the same stroke", () => {
  for (const glyph of OUTLINED) {
    assert.equal(isOutlinedMiniPlayerGlyph(glyph), true, glyph);
    assert.ok(Math.abs(miniPlayerGlyphStroke(glyph) - MINI_PLAYER_GLYPH.stroke) <= 0.03, `${glyph} strokes ${miniPlayerGlyphStroke(glyph).toFixed(2)} pt`);
  }
});

test("filled glyphs keep the base size and weight", () => {
  for (const glyph of ["pause.fill", "play.fill", "forward.fill", "backward.fill"]) {
    assert.equal(isOutlinedMiniPlayerGlyph(glyph), false, glyph);
    assert.deepEqual(miniPlayerGlyph(glyph), { pointSize: MINI_PLAYER_GLYPH.size, weight: MINI_PLAYER_GLYPH.weight });
  }
});

test("artwork corners follow the capsule's end on the left and stay small on the right", () => {
  assert.deepEqual(concentricArtCorners(28, 8, 10), { borderTopLeftRadius: 20, borderBottomLeftRadius: 20, borderTopRightRadius: 10, borderBottomRightRadius: 10 });
  assert.deepEqual(concentricArtCorners(15, 4, 6), { borderTopLeftRadius: 11, borderBottomLeftRadius: 11, borderTopRightRadius: 6, borderBottomRightRadius: 6 });
  assert.equal(concentricArtCorners(8, 6, 4).borderTopLeftRadius, 4);
});

test("the mini player takes the page bar's tone while browsing, so its lens is never clamped dark over a light page", () => {
  assert.equal(miniPlayerDark(false, false, true), false);
  assert.equal(miniPlayerDark(false, true, false), true);
  assert.equal(miniPlayerDark(false, null, true), true);
  assert.equal(miniPlayerDark(false, null, false), false);
  assert.equal(miniPlayerDark(true, false, false), true);
});
