import assert from "node:assert/strict";
import test from "node:test";
import { readFileSync } from "node:fs";
import { themedBackdropTheme, treatmentBackdropTheme, WINDOW_BACKDROP_CAPABILITY } from "./backdropTheme.ts";
import { baseLine, baseStops, GRAIN_POINTS, FILM_GRAIN_POINTS, overlayLine, swatchColors } from "./shims/web/gl/themeSwatch.ts";

const PURPLE = [0.45, 0.3, 0.5, 1, 0.6, 0.45, 0.3, 1, 0.2, 0.3, 0.6, 0.8];

test("a themed profile's native backdrop paints the same under colour, gradients and grain the shell painted", () => {
  const size = { width: 300, height: 860 };
  const theme = themedBackdropTheme({ colors: PURPLE, opacity: 0.9, underlayAlpha: 0.4, grain: 0.3, texture: "sand", angle: 160, dark: true }, size);
  const [under, base, overlay, grain] = theme.layers;
  assert.equal(under.kind, "fill");
  assert.equal(under.opacity, 1);
  assert.equal(under.color[3], 1);
  assert.equal(base.kind, "gradient");
  const line = baseLine(size.width, size.height, 160);
  assert.deepEqual(base.start, [+line.x1.toFixed(5), +line.y1.toFixed(5)]);
  assert.deepEqual(base.end, [+line.x2.toFixed(5), +line.y2.toFixed(5)]);
  assert.equal(base.stops.length, baseStops(swatchColors(PURPLE)).length);
  assert.equal(base.opacity, 0.9);
  assert.ok(base.stops.every(({ color }) => color[4] === 0 && color.slice(0, 4).every((v) => v >= 0 && v <= 1)));
  const overLine = overlayLine(size.width, size.height, 160);
  assert.deepEqual(overlay.start, [+overLine.x1.toFixed(5), +overLine.y1.toFixed(5)]);
  assert.equal(overlay.stops[0].color[3], 0);
  assert.deepEqual(grain, { kind: "grain", texture: "sand", opacity: 0.3, points: GRAIN_POINTS });
  assert.equal(themedBackdropTheme({ colors: PURPLE.slice(0, 8), opacity: 1, underlayAlpha: 0, dark: false }, size).layers.length, 2);
  assert.equal(themedBackdropTheme({ colors: PURPLE, opacity: 1, underlayAlpha: 0, dark: false }, size).layers[1].start.length, 2);
});

test("a stock profile's native backdrop paints the window treatment and the preset film grain", () => {
  const theme = treatmentBackdropTheme({ dark: true, tintColor: "#7a4f8a", grainOpacity: 0.09, grainScale: 1 });
  const [base, tint, grain] = theme.layers;
  assert.deepEqual(base, { kind: "fill", color: [0, 0, 0, 0.4, 0], opacity: 1 });
  assert.equal(tint.kind, "gradient");
  assert.deepEqual([tint.start, tint.end], [[0.5, 0], [0.5, 1]]);
  assert.equal(tint.opacity, 0.5);
  assert.ok(tint.stops.every(({ color }) => color[4] === 1 && color[3] === 0.36));
  assert.deepEqual(grain, { kind: "grain", texture: "film", opacity: 0.09, points: FILM_GRAIN_POINTS });
  assert.equal(treatmentBackdropTheme({ dark: false, grainOpacity: 0 }).layers.length, 2);
  assert.equal(treatmentBackdropTheme({ dark: false, grainOpacity: 0.1, grainScale: 2 }).layers[2].points, FILM_GRAIN_POINTS * 2);
  assert.equal(treatmentBackdropTheme({ dark: false }).layers[0].color[3], 0.8);
});

test("only the window's root backdrop is painted natively; Peek and Little Ardia keep their shell paint", () => {
  const shaders = readFileSync(new URL("./shims/shaders.tsx", import.meta.url), "utf8");
  assert.match(shaders, /const nativeTheme = nativeThemeAvailable && backdropRoot;/);
  assert.match(shaders, /if \(behindGlass && nativeTheme\) return <View ref=\{layer\} pointerEvents="none" style=\{style\} \/>;/);
  const root = readFileSync(new URL("./rootBackdropUi.tsx", import.meta.url), "utf8");
  assert.match(root, /<NativeBackdropRoot\.Provider value=\{true\}>/);
  const vite = readFileSync(new URL("../vite.config.ts", import.meta.url), "utf8");
  assert.match(vite, /components\/ui\/index\.ts"\)\}\\0\$\{here\("\.\.\/browser\/src\/App\.tsx"\)\}`, here\("\.\/src\/rootBackdropUi\.tsx"\)/);
  assert.match(readFileSync(new URL("./ProfileTintTimeline.tsx", import.meta.url), "utf8"), /import \{ WindowBackdrop \} from "\.\/rootBackdropUi";/);
  for (const overlay of ["../../browser/src/components/peek/PeekOverlay.tsx", "./PeekOverlay.tsx", "../../browser/src/components/littleArdia/LittleArdiaWindow.tsx"]) {
    const source = readFileSync(new URL(overlay, import.meta.url), "utf8");
    assert.doesNotMatch(source, /NativeBackdropRoot|rootBackdropUi/, `${overlay} must keep painting its backdrop in the shell`);
  }
  assert.ok(!/rootBackdropUi/.test(vite.split("\n").filter((line) => /PeekOverlay|LittleArdia/.test(line)).join("\n")));
  assert.equal(WINDOW_BACKDROP_CAPABILITY, "shell.windowBackdrop");
});

