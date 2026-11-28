export const downloadIndicatorLayout = {
  bar: { ring: 22, stroke: 2, slot: 30 },
  pill: { ring: 16, stroke: 1.6, slot: 22 },
  arrowShare: 0.44,
  wingShare: 0.42,
  arrowStroke: 0.85,
  trackOpacity: 0.25,
  indeterminateShare: 0.25,
  spinMs: 1000,
  checkFromScale: 0.7,
  glyphGrid: 16,
  checkTick: [
    [4.5, 8.3],
    [6.8, 10.6],
    [11.5, 5.6],
  ],
  tickStroke: 2,
  warningCorner: 4.5,
  warningBar: { top: 3.6, bottom: 9 },
  warningDot: { y: 12.1, r: 1.2 },
  warningEdge: 1,
} as const;

export type BarShade = "light" | "dark";

export const downloadOutcomeInk = {
  check: {
    light: { fill: "#1E8437", glyph: "#FFFFFF" },
    dark: { fill: "#30D158", glyph: "#0E0F10" },
  },
  warning: {
    light: { fill: "#F5B335", glyph: "#1C1C1E", edge: "#A86F00" },
    dark: { fill: "#FFB224", glyph: "#1C1C1E", edge: null },
  },
} as const;
