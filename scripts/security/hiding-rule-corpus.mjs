import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { embedded, FILTER_SYNTAX, HOSTILE_STRINGS, LINE_BREAKS } from "./hostile-inputs.mjs";

const read = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
const declared = (source, pattern, where) => {
  const found = pattern.exec(source)?.[1];
  if (!found) throw new Error(`${where} no longer declares its hiding rule where the corpus reads it`);
  return found;
};

export const HIDING_RULE_CAP = 1024;

export function hidingRuleSources() {
  return {
    app: declared(read("apps/browser/src/state/site/hiddenElements.ts"), /const HIDING_RULE = \/(.+?)\/;/, "hiddenElements.ts"),
    mac: declared(read("packages/ardiacore/ios/ArdiaContentBlocker.mm"), /const savedHidingRule = \/(.+?)\/;/, "ArdiaContentBlocker.mm").replace(/\\\\/g, "\\"),
    linuxBridge: declared(read("engine/ardiacore-linux/content-blocker/ardia-linux-bridge.js"), /const savedHidingRule = \/(.+?)\/;/, "ardia-linux-bridge.js"),
  };
}

export function hidingRuleCaps() {
  return {
    app: Number(declared(read("apps/browser/src/state/site/hiddenElements.ts"), /const MAX_FILTER = (\d+);/, "hiddenElements.ts")),
    mac: Number(declared(read("packages/ardiacore/ios/ArdiaContentBlocker.mm"), /f\.length > (\d+) \|\| !savedHidingRule/, "ArdiaContentBlocker.mm")),
    linuxBridge: Number(declared(read("engine/ardiacore-linux/content-blocker/ardia-linux-bridge.js"), /f\.length > (\d+) \|\| !savedHidingRule/, "ardia-linux-bridge.js")),
    linuxNative: Number(declared(read("engine/ardiacore-linux/src/ardia/linux/ac_linux_site_controls.h"), /kMaxHidingRuleUnits = (\d+);/, "ac_linux_site_controls.h")),
  };
}

const HOST = "ardia-fixture.test";
const SELECTOR_SHAPES = (s) => [...embedded(s, "div", "p"), `[data-testid="${s}"]`, `div > a[data-qa="${s}"] span`];
const EDGES = [
  "div > p", "a[href^=\"/x\"]", "div:has(> p)", "p.été", "span[title=\"😀\"]", "a/b", "*", "div *", "div /x/ *",
  "+js(x)", "^script", " div", " div", " div", " div", " div", " div", " div", "　div", "﻿div",
  "div p", "div﻿p", "div+p", "div^p", "div p", "div​p", "div/*x*/p", "div*/p", "div/p*", "{", "}", "div{x}",
  "\u0085", " ", " ", "\u007f", "\u0000", "\u001f", "\t", "\r", "\n", "\f", "\v",
];
const AT_CAP = (unit) => unit.repeat(Math.floor((HIDING_RULE_CAP - HOST.length - 2) / unit.length));

export function hidingRuleCorpus() {
  const filters = new Set();
  const add = (filter) => filters.add(filter.toWellFormed());
  for (const { value } of HOSTILE_STRINGS) {
    add(value);
    add(`${HOST}${value}`);
    for (const selector of SELECTOR_SHAPES(value)) add(`${HOST}##${selector}`);
  }
  add(`${HOST}##head${FILTER_SYNTAX.commentOpener}${LINE_BREAKS.cr}*${FILTER_SYNTAX.scriptlet}${LINE_BREAKS.cr}${FILTER_SYNTAX.commentCloser}`);
  for (const edge of EDGES) for (const selector of embedded(edge, "div", "p")) add(`${HOST}##${selector}`);
  for (const unit of ["x", "é", "一", "😀"]) {
    const full = `${HOST}##${AT_CAP(unit)}`;
    add(full);
    add(`${full}x`);
    add(`${full}${unit}`);
  }
  for (const host of ["", "A.test", "a_b.test", "a.test#", "a test", "a.test\n"]) add(`${host}##div`);
  const rule = new RegExp(hidingRuleSources().app);
  return [...filters].map((filter) => ({ filter, saved: filter.length <= HIDING_RULE_CAP && rule.test(filter) }));
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const out = process.argv[2];
  if (!out || out === "-h" || out === "--help") {
    console.log("usage: hiding-rule-corpus.mjs <out file>\nWrites the shared hiding-rule corpus, one `<0|1> <filter as UTF-8 hex>` line per filter, for native guards to check against.");
    process.exit(out ? 0 : 64);
  }
  const lines = hidingRuleCorpus().map(({ filter, saved }) => `${saved ? 1 : 0} ${Buffer.from(filter, "utf8").toString("hex")}\n`);
  writeFileSync(out, lines.join(""));
}
