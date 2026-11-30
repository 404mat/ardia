import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../browser/store.ts");
const { activeTabId } = await import("../browser/model.ts");
await import("../../test-native/index.ts");
const { sameSiteTitles } = await import("./sameSiteTitles.ts");
const { stripListSections } = await import("../sidebar/stripList.ts");
const { followActivation, detourKey, takeReturn, forgetDetours, takeForegroundLink } = await import("./detours.ts");
const { userClose } = await import("./closeActivation.ts");
const { withStagedTabStripKept } = await import("../settings/tabStripUpgrade.ts");
const { newTabPositionIn, returnsToSource, stripModeOf } = await import("./stripMode.ts");
const { SETTING_SPECS } = await import("../settings/settings.ts");
const organize = await import("../pins/tabGrouping.ts");

let clock = Date.now();
Date.now = () => (clock += 1000);
const S = () => useBrowser.getState();
const short = (id) => (S().tabs[id].url ? S().tabs[id].url.replace(/^https:\/\/|\.com\/?$/g, "") : `new:${id}`);
const order = (w) => S().windows[w].tabIds.map(short);
const shown = (w) => short(activeTabId(S(), w));
const you = () => ({ consent: null });

function strip(mode, ...hosts) {
  S().hydrate({});
  S().updateSettings({ cmdClickCreatesTabGroup: false, tabLayout: "top", tabStripMode: mode });
  const w = S().createWindow({ url: `https://${hosts[0]}.com/` });
  const ids = [S().windows[w].tabIds[0], ...hosts.slice(1).map((h) => S().newTab(w, { url: `https://${h}.com/`, background: true }))];
  S().activate(ids[0]);
  return { w, ids };
}

test("same-site tabs drop the site name and the leading words they share", () => {
  const titles = sameSiteTitles([
    { id: "a", title: "javascript - How to debounce - Stack Overflow", site: "stackoverflow.com" },
    { id: "b", title: "javascript - Promise.race timeout - Stack Overflow", site: "stackoverflow.com" },
    { id: "c", title: "Inbox (3) - Gmail", site: "mail.google.com" },
    { id: "d", title: "Weather", site: "weather.com" },
  ]);
  assert.equal(titles.get("a"), "How to debounce");
  assert.equal(titles.get("b"), "Promise.race timeout");
  assert.equal(titles.has("c"), false, "a site with one tab keeps its title");
  assert.equal(titles.has("d"), false);
});

test("a title never trims to nothing: identical same-site titles stay whole", () => {
  const titles = sameSiteTitles([
    { id: "a", title: "GitHub", site: "github.com" },
    { id: "b", title: "GitHub", site: "github.com" },
    { id: "c", title: "Pull request #12 · ardia/ardia", site: "github.com" },
  ]);
  assert.equal(titles.has("a"), false);
  assert.equal(titles.has("b"), false);
  assert.equal(titles.has("c"), false, "nothing in common, nothing dropped");
});

test("trimming never leaves two different same-site titles looking the same", () => {
  const titles = sameSiteTitles([
    { id: "a", title: "Project Alpha Overview", site: "docs.example" },
    { id: "b", title: "Project Alpha Settings", site: "docs.example" },
    { id: "c", title: "Project Beta Overview", site: "docs.example" },
    { id: "d", title: "Project Beta Settings", site: "docs.example" },
  ]);
  assert.deepEqual(["a", "b", "c", "d"].map((id) => titles.get(id)), ["Alpha Overview", "Alpha Settings", "Beta Overview", "Beta Settings"]);
});

test("same-site titles for hundreds of tabs on one site take milliseconds, not seconds", () => {
  const verbs = ["debounce", "throttle", "memoize"];
  const tabs = Array.from({ length: 400 }, (_, i) => ({ id: `t${i}`, title: `javascript - How to ${verbs[i % 3]} a function call number ${i} - Stack Overflow`, site: "stackoverflow.com" }));
  const started = performance.now();
  const titles = sameSiteTitles(tabs);
  const took = performance.now() - started;
  assert.ok(took < 500, `${took.toFixed(0)} ms`);
  assert.equal(new Set(titles.values()).size, 400);
  assert.equal(titles.get("t7"), "7");
});

test("Simple's list is every tab in strip order; Genius's starts with Playing, then Recent", () => {
  const order = ["a", "b", "c", "d", "e", "f", "g", "h"];
  const used = { a: 1, b: 9, c: 3, d: 8, e: 2, f: 7, g: 6, h: 5 };
  assert.deepEqual(stripListSections(false, order, new Set(["c"]), (id) => used[id], "a"), [{ kind: "all", ids: order }]);
  const genius = stripListSections(true, order, new Set(["g", "c"]), (id) => used[id], "b");
  assert.deepEqual(genius.map((s) => s.kind), ["playing", "recent", "all"]);
  assert.deepEqual(genius[0].ids, ["c", "g"], "playing tabs in strip order");
  assert.deepEqual(genius[1].ids, ["d", "f", "h", "e", "a"], "five most recent, without the current or playing tabs");
  assert.deepEqual(genius[2].ids, order);
});

test("new users get Simple; an install from before the modes keeps the staged fit", () => {
  assert.equal(SETTING_SPECS.tabStripMode.default, "simple");
  const meta = { chosen: [], inferred: [] };
  const kept = withStagedTabStripKept({ tabLayout: "top" }, meta);
  assert.equal(kept.settings.tabStripMode, "classic");
  assert.equal(kept.settingsMeta, meta, "keeping it is not a choice the user made");
  const chosen = withStagedTabStripKept({ tabStripMode: "genius" }, meta);
  assert.equal(chosen.settings.tabStripMode, "genius");
  assert.equal(withStagedTabStripKept(undefined, meta).settings, undefined);
  S().hydrate({});
  assert.equal(S().settings.tabStripMode, "simple");
});

test("the mode applies only to windows with tabs across the top", () => {
  const { w } = strip("genius", "a");
  assert.equal(stripModeOf(S(), w), "genius");
  S().updateSettings({ tabLayout: "sidebar" });
  assert.equal(stripModeOf(S(), w), "classic");
});

test("Genius: a link opens right after its source, after earlier tabs opened from it", () => {
  const { w, ids } = strip("genius", "a", "b", "c");
  const [a] = ids;
  S().newTab(w, { url: "https://x.com/", openerId: a, background: true });
  S().newTab(w, { url: "https://y.com/", openerId: a, background: true });
  S().newTab(w, { url: "https://z.com/", openerId: a });
  assert.deepEqual(order(w), ["a", "x", "y", "z", "b", "c"]);
});

test("Genius: a later foreground link still lands after the earlier ones, though opening one forgets openers", () => {
  const { w, ids } = strip("genius", "a", "b");
  const [a] = ids;
  S().newTab(w, { url: "https://x.com/", openerId: a, background: true });
  S().newTab(w, { url: "https://y.com/", openerId: a, background: true });
  S().newTab(w, { url: "https://z.com/", openerId: a });
  S().activate(a);
  S().newTab(w, { url: "https://q.com/", openerId: a });
  assert.deepEqual(order(w), ["a", "x", "y", "z", "q", "b"]);
});

test("Simple keeps the browser's own placement: a foreground link opens right after its source", () => {
  const { w, ids } = strip("simple", "a", "b", "c");
  S().newTab(w, { url: "https://x.com/", openerId: ids[0], background: true });
  S().newTab(w, { url: "https://z.com/", openerId: ids[0] });
  assert.deepEqual(order(w), ["a", "z", "x", "b", "c"]);
});

test("Genius: ⌘T opens after the active tab unless the user chose a new tab position", () => {
  const { w, ids } = strip("genius", "a", "b", "c");
  S().activate(ids[1]);
  assert.equal(newTabPositionIn(S(), w), "nextToCurrent");
  const n = S().newTab(w, { newTabCommand: true });
  assert.deepEqual(order(w), ["a", "b", `new:${n}`, "c"]);
  S().updateSettings({ newTabPosition: "bottom" });
  assert.equal(newTabPositionIn(S(), w), "bottom");
  const m = S().newTab(w, { newTabCommand: true });
  assert.equal(order(w).at(-1), `new:${m}`);
});

const key = (w) => detourKey(w, S().windows[w].profileId);
const ANCHOR = { tabId: "a", shift: 0 };
const follow = (w, from, to) => followActivation(key(w), from, to, S().tabs[to], takeForegroundLink(to, S().tabs[to]?.lastActiveAt), ANCHOR);
const openDetour = (w, from, url) => {
  const id = S().newTab(w, { url, openerId: from });
  follow(w, from, id);
  return id;
};
const closeByUser = (id) => S().closeTab(id, userClose([id], you()));

test("Genius: closing a link tab you never left returns to its source and its place in the strip", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b] = ids;
  S().activate(b);
  follow(w, ids[0], b);
  const x = openDetour(w, b, "https://x.com/");
  S().activate(ids[3]);
  S().activate(x);
  follow(w, ids[3], x);
  closeByUser(x);
  assert.notEqual(shown(w), "x");
  const y = openDetour(w, b, "https://y.com/");
  assert.equal(shown(w), "y");
  closeByUser(y);
  assert.equal(shown(w), "b");
  assert.deepEqual(takeReturn(detourKey(w, S().windows[w].profileId), b), { leftmost: ANCHOR });
  forgetDetours(detourKey(w, S().windows[w].profileId));
});

test("closing one pane of a split keeps the other pane, even when the closed pane came from a link", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b, c] = ids;
  S().activate(b);
  follow(w, ids[0], b);
  const x = openDetour(w, b, "https://x.com/");
  assert.ok(S().createSplit([x, c]));
  assert.equal(shown(w), "x");
  closeByUser(x);
  assert.equal(shown(w), "c");
  forgetDetours(key(w));
});

test("a new tab position or close side chosen on another device and synced here beats Genius's defaults", () => {
  const { w } = strip("genius", "a", "b", "c");
  assert.equal(newTabPositionIn(S(), w), "nextToCurrent");
  assert.equal(returnsToSource(S(), w), true);
  S().updateSettings({ newTabPosition: "top", afterClosingTab: "tabBelow" }, { fromSync: true });
  assert.equal(newTabPositionIn(S(), w), "top");
  assert.equal(returnsToSource(S(), w), false);
  S().updateSettings({ newTabPosition: "bottom", afterClosingTab: "previouslyActive" }, { fromSync: true });
  assert.equal(newTabPositionIn(S(), w), "nextToCurrent");
  assert.equal(returnsToSource(S(), w), true);
});

test("a source pinned while its close waited for confirmation is no longer a return to source", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b] = ids;
  S().activate(b);
  follow(w, ids[0], b);
  const x = openDetour(w, b, "https://x.com/");
  const pending = userClose([x], you());
  S().pinTabs([b], true);
  S().closeTab(x, pending);
  assert.equal(takeReturn(key(w), b), null);
  forgetDetours(key(w));
});

test("Return to source gives way to an explicit choice and ends when the source is gone", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b] = ids;
  S().activate(b);
  S().updateSettings({ afterClosingTab: "tabBelow" });
  assert.equal(returnsToSource(S(), w), false);
  const x = openDetour(w, b, "https://x.com/");
  closeByUser(x);
  assert.equal(shown(w), "c", "the chosen tab below wins");
  S().updateSettings({ afterClosingTab: "previouslyActive" });
  assert.equal(returnsToSource(S(), w), true);
  S().activate(b);
  const y = openDetour(w, b, "https://y.com/");
  S().closeTab(b);
  closeByUser(y);
  assert.notEqual(shown(w), "b");
  forgetDetours(detourKey(w, S().windows[w].profileId));
});

test("a background link selected later is not a detour, even after it was pinned", () => {
  const { w, ids } = strip("genius", "a", "b", "c");
  const [a] = ids;
  const x = S().newTab(w, { url: "https://x.com/", openerId: a, background: true });
  S().activate(x);
  follow(w, a, x);
  closeByUser(x);
  assert.equal(takeReturn(key(w), a), null, "no return was recorded");
  forgetDetours(key(w));
});

test("a close decided while the detour was live gives way once you left it and came back", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b] = ids;
  S().activate(b);
  const x = openDetour(w, b, "https://x.com/");
  const close = userClose([x], you());
  S().activate(ids[3]);
  follow(w, x, ids[3]);
  S().activate(x);
  follow(w, ids[3], x);
  S().closeTab(x, close);
  assert.equal(takeReturn(key(w), b), null, "the expired detour didn't steer the close");
  forgetDetours(key(w));
});

test("a source inside a collapsed group still takes the close", () => {
  const { w, ids } = strip("genius", "a", "b", "c");
  const [, b, c] = ids;
  const [next, g] = organize.withGroup(S(), [b, c]);
  useBrowser.setState({ ...next, groups: { ...next.groups, [g]: { ...next.groups[g], collapsed: true } } });
  S().activate(b);
  const x = openDetour(w, b, "https://x.com/");
  S().activate(ids[0]);
  S().activate(x);
  follow(w, ids[0], x);
  assert.equal(shown(w), "x");
  forgetDetours(key(w));
  S().activate(b);
  follow(w, x, b);
  const y = openDetour(w, b, "https://y.com/");
  closeByUser(y);
  assert.equal(shown(w), "b");
  assert.ok(takeReturn(key(w), b), "the source was used, though its group is collapsed");
  forgetDetours(key(w));
});

test("duplicate titles don't stop the rest of a site's tabs from being trimmed", () => {
  const titles = sameSiteTitles([
    { id: "a", title: "javascript - How to debounce - Stack Overflow", site: "so" },
    { id: "b", title: "javascript - How to debounce - Stack Overflow", site: "so" },
    { id: "c", title: "javascript - Rust lifetimes - Stack Overflow", site: "so" },
  ]);
  assert.equal(titles.get("a"), "How to debounce");
  assert.equal(titles.get("b"), "How to debounce");
  assert.equal(titles.get("c"), "Rust lifetimes");
});

test("a foreground link opened before Genius isn't a detour when selected again later", () => {
  const { w, ids } = strip("simple", "a", "b");
  const [a] = ids;
  const x = S().newTab(w, { url: "https://x.com/", openerId: a });
  S().activate(a);
  S().updateSettings({ tabStripMode: "genius" });
  S().activate(x);
  follow(w, a, x);
  closeByUser(x);
  assert.equal(takeReturn(key(w), a), null);
  forgetDetours(key(w));
});

test("Genius: a background link opened after a foreground one still lands after it", () => {
  const { w, ids } = strip("genius", "a", "b");
  const [a] = ids;
  S().newTab(w, { url: "https://y.com/", openerId: a, background: true });
  S().newTab(w, { url: "https://z.com/", openerId: a });
  S().activate(a);
  S().newTab(w, { url: "https://q.com/", openerId: a, background: true });
  assert.deepEqual(order(w), ["a", "y", "z", "q", "b"]);
});

test("a close decided before the user chose the tab to the right follows that choice once the detour no longer applies", () => {
  const { w, ids } = strip("genius", "a", "b", "c", "d");
  const [, b] = ids;
  S().activate(b);
  const x = openDetour(w, b, "https://x.com/");
  const close = userClose([x], you());
  S().updateSettings({ afterClosingTab: "tabBelow" });
  S().closeTab(x, close);
  assert.equal(shown(w), "c");
  forgetDetours(key(w));
});
