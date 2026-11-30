import { inkChannels, luminanceContrast, plateLuminance, READABLE_GLYPH, READABLE_TEXT } from "../../lib/readableInk.ts";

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
  glyphInset: 0.75,
} as const;

export type BarShade = "light" | "dark";

export const downloadOutcomeInk = {
  warning: {
    light: { fill: "#F5B335", glyph: "#1C1C1E", edge: "#A86F00" },
    dark: { fill: "#FFB224", glyph: "#1C1C1E", edge: null },
  },
} as const;

export const downloadBars: Record<BarShade, readonly string[]> = {
  light: ["#FFFFFF", "#F2F2F7"],
  dark: ["#1C1C1E", "#000000"],
};

const MARK_ON_DARK_FILL = "#FFFFFF";
const MARK_ON_LIGHT_FILL = "#0E0F10";

export type AccentSource = { fill: string; ink: string; on: string };

export type DownloadAccent = { arc: string; checkFill: string; checkMark: string };

const luminanceOf = (color: string) => {
  const [red, green, blue] = inkChannels(color);
  return plateLuminance(red, green, blue);
};

export const colorContrast = (one: string, other: string) => luminanceContrast(luminanceOf(one), luminanceOf(other));

const standsOff = (color: string, bars: readonly string[]) => bars.every((bar) => colorContrast(color, bar) >= READABLE_GLYPH);

export function downloadAccent({ fill, ink, on }: AccentSource, bars: readonly string[]): DownloadAccent {
  const checkFill = standsOff(fill, bars) ? fill : ink;
  const checkMark = colorContrast(on, checkFill) >= READABLE_TEXT ? on : colorContrast(MARK_ON_DARK_FILL, checkFill) >= colorContrast(MARK_ON_LIGHT_FILL, checkFill) ? MARK_ON_DARK_FILL : MARK_ON_LIGHT_FILL;
  return { arc: ink, checkFill, checkMark };
}
