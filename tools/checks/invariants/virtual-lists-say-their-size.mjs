import assert from "node:assert/strict";
import { test } from "node:test";
import { production, read, rust, ui } from "../../../scripts/lib/gpui-source.mjs";

const unsized = [
  "bookmarks_bar/menus.rs",
  "popovers/downloads.rs",
  "settings/general_subpages.rs",
  "settings/memo.rs",
  "settings/mod.rs",
  "settings/panes.rs",
  "settings/subpages/extensions.rs",
  "shell_widgets.rs",
  "sidebar/live_folders.rs",
  "sidebar/mod.rs",
  "sidebar/search_tabs.rs",
].map((path) => `${ui}/${path}`);

test("a list that draws only its visible rows tells screen readers how many it has", () => {
  const sources = rust(ui).map((path) => [path, production(read(path))]);
  const silent = sources
    .filter(([path, source]) => !path.endsWith("/primitives/virtual_list.rs") && /\bvirtual_list\(/.test(source))
    .filter(([, source]) => !/\.a11y_set_size\(/.test(source) || !/\.a11y_set_item\(/.test(source))
    .map(([path]) => path);
  assert.deepEqual(silent.sort(), unsized, "give the list a11y_set_size and each row a11y_set_item, and take a fixed file off this list");
  const direct = sources.filter(([path, source]) => !path.endsWith("/primitives/a11y/set.rs") && /\.aria_(?:size_of|position_in)_set\(/.test(source));
  assert.deepEqual(direct.map(([path]) => path), [], "use a11y_set_size on the list and a11y_set_item on its rows");
});
