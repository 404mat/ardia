import { hostPillLayout } from "../browsing/hostPillTokens";

export const MINI_PLAYER_GLYPH = { size: 18, inkHeight: 16, weight: "medium", box: 26 } as const;

const INK_HEIGHT_AT_SIZE: Record<string, number> = { "pause.fill": 15.0, "play.fill": 15.3, "pip.enter": 18.7, "pip.exit": 18.7, xmark: 13.7 };

const inkHeightAtSize = (glyph: string) => INK_HEIGHT_AT_SIZE[glyph] ?? (/^go(forward|backward)\.\d+$/.test(glyph) ? 19.7 : MINI_PLAYER_GLYPH.inkHeight);

export const miniPlayerGlyphSize = (glyph: string) => Math.round((MINI_PLAYER_GLYPH.size * MINI_PLAYER_GLYPH.inkHeight * 2) / inkHeightAtSize(glyph)) / 2;

export const MINI_PLAYER_BESIDE = { width: 64, gap: 8, height: hostPillLayout.height, art: 22, artRadius: 6, glyph: 14, button: 30 } as const;
