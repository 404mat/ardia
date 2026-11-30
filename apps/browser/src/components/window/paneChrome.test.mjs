import assert from "node:assert/strict";
import { test } from "node:test";
const { cardChrome, developerBarShown, frozenPageTop, paneBar } = await import("./paneChrome.ts");

const card = (o = {}) => cardChrome({ addressInSidebar: false, small: false, minimal: false, split: false, fullscreen: false, hideWhileScrolling: false, hideToolbar: false, ...o });
const shown = { visible: true, fullscreen: false, lingering: false };
const warm = { visible: false, fullscreen: false, lingering: false };
const lingering = { visible: true, fullscreen: false, lingering: true };

test("a window that isn't split keeps one toolbar above its panes, and each shown pane draws only its band", () => {
  assert.deepEqual(card(), { kind: "window", autoHide: false, hidden: false });
  assert.deepEqual(paneBar(card(), shown), { kind: "backdrop" });
  assert.deepEqual(paneBar(card(), warm), { kind: "spacer" });
});

test("split panes and a window with a full-screen page keep a toolbar in each pane", () => {
  assert.deepEqual(card({ split: true }), { kind: "pane", autoHide: false, hidden: false });
  assert.deepEqual(paneBar(card({ split: true }), shown), { kind: "toolbar" });
  assert.deepEqual(paneBar(card({ split: true }), warm), { kind: "spacer" });
  assert.deepEqual(card({ fullscreen: true }), { kind: "pane", autoHide: false, hidden: false });
  assert.deepEqual(paneBar(card({ fullscreen: true }), shown), { kind: "toolbar" });
});

test("the full-screen page itself has no toolbar", () => {
  assert.deepEqual(paneBar(card({ fullscreen: true }), { ...shown, fullscreen: true }), { kind: "none" });
  assert.deepEqual(paneBar(card({ fullscreen: true, hideWhileScrolling: true }), { ...shown, fullscreen: true }), { kind: "none" });
});

test("a small window and the address bar in the sidebar draw no toolbar on the card, and never hide one while scrolling", () => {
  for (const o of [{ small: true }, { addressInSidebar: true }, { minimal: true }, { minimal: true, split: true, hideWhileScrolling: true }, { small: true, hideWhileScrolling: true }, { addressInSidebar: true, hideWhileScrolling: true, split: true }]) {
    assert.deepEqual(card(o), { kind: "none" });
    assert.deepEqual(paneBar(card(o), shown), { kind: "none" });
  }
});

test("hide while scrolling: the window's bar follows the shown pane, which draws the backdrop and publishes its motion", () => {
  const chrome = card({ hideWhileScrolling: true });
  assert.deepEqual(chrome, { kind: "window", autoHide: true, hidden: false });
  assert.deepEqual(paneBar(chrome, shown), { kind: "autoHide", bar: "window" });
  assert.deepEqual(paneBar(chrome, warm), { kind: "autoHide", bar: null });
});

test("Hide Toolbar hides the bar on the same path as hide while scrolling, and nowhere the card has no toolbar", () => {
  assert.deepEqual(card({ hideToolbar: true }), { kind: "window", autoHide: true, hidden: true });
  assert.deepEqual(paneBar(card({ hideToolbar: true }), shown), { kind: "autoHide", bar: "window" });
  for (const o of [{ small: true }, { addressInSidebar: true }, { minimal: true }]) assert.deepEqual(card({ ...o, hideToolbar: true }), { kind: "none" });
});

test("hide while scrolling in a split: each pane hides its own bar", () => {
  assert.deepEqual(paneBar(card({ split: true, hideWhileScrolling: true }), shown), { kind: "autoHide", bar: "pane" });
  assert.deepEqual(paneBar(card({ split: true, hideWhileScrolling: true }), lingering), { kind: "autoHide", bar: "pane" });
});

test("a New Tab page lingering under the new tab keeps its band but doesn't take over the window's bar", () => {
  assert.deepEqual(paneBar(card(), lingering), { kind: "backdrop" });
  assert.deepEqual(paneBar(card({ hideWhileScrolling: true }), lingering), { kind: "autoHide", bar: "backdrop" });
});

test("the developer bar shows only where no toolbar already holds the address", () => {
  const on = { developerMode: true, small: false, fullscreen: false };
  assert.equal(developerBarShown({ kind: "none" }, on), true);
  assert.equal(developerBarShown({ kind: "window", autoHide: false, hidden: false }, on), false);
  assert.equal(developerBarShown({ kind: "pane", autoHide: true, hidden: false }, on), false);
  assert.equal(developerBarShown({ kind: "none" }, { ...on, developerMode: false }), false);
  assert.equal(developerBarShown({ kind: "none" }, { ...on, small: true }), false);
  assert.equal(developerBarShown({ kind: "none" }, { ...on, fullscreen: true }), false);
});

test("a frozen page starts below the bars the card really shows, so with the address bar in the sidebar it never covers the bookmarks bar", () => {
  const bars = { toolbar: 41, developerBar: 0, bookmarksBar: 30 };
  assert.equal(frozenPageTop(card(), bars), 71);
  assert.equal(frozenPageTop(card({ hideToolbar: true }), bars), 0);
  assert.equal(frozenPageTop(card({ hideWhileScrolling: true }), bars), 0);
  for (const o of [{ addressInSidebar: true, hideToolbar: true }, { addressInSidebar: true, hideWhileScrolling: true }, { minimal: true, hideToolbar: true }]) assert.equal(frozenPageTop(card(o), bars), 30);
  assert.equal(frozenPageTop(card({ addressInSidebar: true }), { ...bars, developerBar: 28 }), 58);
});
