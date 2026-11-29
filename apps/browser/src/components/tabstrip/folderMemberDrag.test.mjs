import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../../state/browser/store.ts");
const folders = await import("../../state/pins/tileFolders.ts");
const { dropTabsAt } = await import("../../state/tabs/topStrip.ts");
const { pinOut } = await import("./dockCross.ts");
const { dragGeometry, folderDragSelection } = await import("./stripGroups.ts");

const S = () => useBrowser.getState();

test("dragging one inactive tile-folder member to the list unpins only that tab and keeps the remaining folder", () => {
  S().hydrate({});
  const w = S().createWindow({ url: "https://home.example/" });
  const [a, b, c, list] = ["a", "b", "c", "list"].map((host) => S().newTab(w, { url: `https://${host}.example/`, background: true }));
  S().pinTabs([a, b, c], true);
  const created = folders.newTileFolder(S(), [a, b, c], "Reading");
  useBrowser.setState(created.state, true);

  const selection = folderDragSelection(folders.folderMembers(S(), w, created.folderId), b);
  dropTabsAt(selection.tabIds, { kind: "tab" }, { zone: "list", beforeId: list });

  assert.equal(S().tabs[b].pin, null);
  assert.equal(folders.folderMembers(S(), w, created.folderId).includes(b), false);
  assert.deepEqual(folders.folderMembers(S(), w, created.folderId), [a, c]);
  assert.equal(S().tabs[a].pin?.folder?.id, created.folderId);
  assert.equal(S().tabs[c].pin?.folder?.id, created.folderId);
});

test("a member leaving a multi-tab folder keeps the dock cell in place while the list makes room", () => {
  const dock = {
    ids: ["folder:f", "pinned"],
    left: -100,
    geometry: dragGeometry([{ tabIds: ["a", "b", "c"], width: 34 }, { tabIds: ["pinned"], width: 34 }], 2),
  };
  const strip = {
    dock,
    top: dragGeometry([{ tabIds: ["first"], width: 100 }, { tabIds: ["second"], width: 100 }], 4),
    chip: 100,
    grow: {},
  };
  const leave = pinOut(() => strip, 0, { keepDockCell: true });
  assert.equal(leave.at(150, 0), true);
  const landing = leave.land(150, 0, ["b"]);
  assert.equal(landing?.dx, 100);
});
