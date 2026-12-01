import assert from "node:assert/strict";
import { test } from "node:test";
import { mount } from "../../test-hooks.mjs";
globalThis.require ??= (asset) => ({ uri: asset });
const { ScrollView } = await import("react-native");
const { useBrowser } = await import("../../state/browser/store.ts");
const { setSidebarUi } = await import("../../state/sidebar/sidebarUi.ts");
const { setLive } = await import("../../state/tabs/tabLive.ts");
const { SearchTabs } = await import("./SearchTabs.tsx");
const { listOffsetOf, SEARCH_ROW, SEARCH_MAX_ROWS, sectionHeading } = await import("./searchListGeometry.ts");

const S = () => useBrowser.getState();

function openPanel(mode, count) {
  S().hydrate({});
  S().updateSettings({ cmdClickCreatesTabGroup: false, tabLayout: "top", tabStripMode: mode });
  const w = S().createWindow({ url: "https://t0.example/" });
  const ids = [S().windows[w].tabIds[0], ...Array.from({ length: count - 1 }, (_, i) => S().newTab(w, { url: `https://t${i + 1}.example/`, background: true }))];
  S().activate(ids[0]);
  setSidebarUi({ searchTabs: w });
  const shell = mount(SearchTabs, { props: { windowId: w, windowWidth: 1200 } });
  const opened = shell.value;
  shell.unmount();
  const panel = mount(opened.type, { props: opened.props });
  return { w, ids, panel };
}

function find(node, match, out = []) {
  if (Array.isArray(node)) {
    for (const child of node) find(child, match, out);
    return out;
  }
  if (!node || typeof node !== "object") return out;
  if (match(node)) out.push(node);
  find(node.props?.children, match, out);
  return out;
}

const list = (tree) => find(tree, (n) => n.type === ScrollView)[0];
const resultRows = (tree) => find(tree, (n) => typeof n.props?.onHover === "function" && n.props?.row);
const sectionTitles = (tree) => find(tree, (n) => typeof n.props?.title === "string" && n.props?.inset !== undefined).map((n) => n.props.title);

test("hovering a row far down the list highlights it without scrolling the list", () => {
  const { panel } = openPanel("simple", 16);
  const before = list(panel.value).props.contentOffset;
  const rows = resultRows(panel.value);
  assert.ok(rows.length >= 14);
  rows[13].props.onHover();
  assert.equal(resultRows(panel.value)[13].props.selected, true);
  assert.deepEqual(list(panel.value).props.contentOffset, before);
  panel.unmount();
  setSidebarUi({ searchTabs: null });
});

test("Genius's Playing section follows audio that starts and stops while the list is open", () => {
  const { ids, panel } = openPanel("genius", 4);
  assert.equal(sectionTitles(panel.value).includes("Playing"), false);
  setLive(ids[2], { playingAudio: true });
  assert.equal(sectionTitles(panel.value)[0], "Playing");
  setLive(ids[2], { playingAudio: false });
  assert.equal(sectionTitles(panel.value).includes("Playing"), false);
  panel.unmount();
  setSidebarUi({ searchTabs: null });
});

test("scrolling to a selected row counts the section headings above it, not just the rows", () => {
  const sizes = [1, 5, 12, 3, 8];
  const heading = sectionHeading();
  assert.ok(heading > 0);
  const row = 14;
  const top = 3 * heading + row * SEARCH_ROW;
  assert.equal(listOffsetOf(sizes, row), top - (SEARCH_MAX_ROWS - 2) * SEARCH_ROW);
  assert.equal(listOffsetOf([0, 4, 6], 5), Math.max(0, 2 * heading + 5 * SEARCH_ROW - (SEARCH_MAX_ROWS - 2) * SEARCH_ROW));
  assert.equal(listOffsetOf(sizes, 0), 0);
});
