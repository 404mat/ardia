import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { test } from "node:test";

const SRC = join(import.meta.dirname, "..", "src");

const PER_FRAME = new Set(["transform", "opacity"]);

const REDRAWS_OR_LAYS_OUT = new Set([
  "borderRadius",
  "borderTopLeftRadius",
  "borderTopRightRadius",
  "borderBottomLeftRadius",
  "borderBottomRightRadius",
  "backgroundColor",
  "borderColor",
  "borderWidth",
  "shadowColor",
  "shadowOpacity",
  "shadowRadius",
  "elevation",
  "overflow",
  "zIndex",
  "width",
  "height",
  "top",
  "left",
  "right",
  "bottom",
]);

const KNOWN = {
  "components/browsing/AddressFace.tsx": 1,
  "components/browsing/PageMenu.tsx": 2,
  "components/browsing/PagePull.tsx": 1,
  "components/search/SearchTray.tsx": 1,
  "components/tabs/ContainedDeck.tsx": 1,
  "components/tabs/MaterialDeckCard.tsx": 1,
  "components/ui/MaterialSurfaces.tsx": 1,
  "components/ui/PressInPlace.tsx": 1,
  "components/ui/Sheet.tsx": 1,
};

function sources(dir) {
  return readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    if (statSync(path).isDirectory()) return sources(path);
    return /\.tsx?$/.test(name) && !/\.test\.tsx?$/.test(name) ? [path] : [];
  });
}

export function mixedStyles(text) {
  const found = [];
  const opener = /useAnimatedStyle\(/g;
  for (let match = opener.exec(text); match; match = opener.exec(text)) {
    let depth = 1;
    let at = opener.lastIndex;
    while (depth > 0 && at < text.length) {
      if (text[at] === "(") depth += 1;
      else if (text[at] === ")") depth -= 1;
      at += 1;
    }
    const keys = new Set([...text.slice(opener.lastIndex, at).matchAll(/[{,]\s*([A-Za-z]+)\s*:/g)].map((key) => key[1]));
    const perFrame = [...keys].filter((key) => PER_FRAME.has(key));
    const heavy = [...keys].filter((key) => REDRAWS_OR_LAYS_OUT.has(key));
    if (perFrame.length && heavy.length) found.push({ line: text.slice(0, match.index).split("\n").length, perFrame, heavy });
  }
  return found;
}

test("an animated style that moves or fades every frame doesn't also carry a prop that redraws or lays out the view", () => {
  const over = [];
  for (const path of sources(SRC)) {
    const file = relative(SRC, path);
    const mixed = mixedStyles(readFileSync(path, "utf8"));
    const allowed = KNOWN[file] ?? 0;
    if (mixed.length > allowed) {
      over.push(`${file}: ${mixed.map((style) => `line ${style.line} returns ${style.heavy.join(", ")} with ${style.perFrame.join(", ")}`).join("; ")}`);
    }
  }
  assert.deepEqual(
    over,
    [],
    "Reanimated re-sends a whole animated style whenever any of its values changes, so a radius, colour or size returned beside a per-frame transform or opacity is set again on every frame and redraws or re-lays out the view. Give it its own useAnimatedStyle.",
  );
});

test("the list of known mixed styles only shrinks", () => {
  for (const [file, allowed] of Object.entries(KNOWN)) {
    const mixed = mixedStyles(readFileSync(join(SRC, file), "utf8")).length;
    assert.ok(mixed <= allowed, `${file} has ${mixed}`);
    assert.equal(mixed, allowed, `${file} now mixes ${mixed} style(s), fewer than ${allowed}: lower its entry in KNOWN`);
  }
});

test("the check sees a radius beside a scale and not two styles kept apart", () => {
  assert.equal(mixedStyles("const a = useAnimatedStyle(() => ({ transform: [{ scale: s.value }], borderRadius: r }));").length, 1);
  assert.equal(mixedStyles("const a = useAnimatedStyle(() => ({ transform: [{ scale: s.value }] }));\nconst b = useAnimatedStyle(() => ({ borderRadius: r }));").length, 0);
});
