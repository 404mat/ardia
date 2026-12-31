import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, read } from "../../../scripts/lib/gpui-source.mjs";

test("native share pickers never use the host view's origin as a placeholder (#20328)", () => {
  for (const [path, name] of [
    ["menu_bridge/macos/mod.rs", "share_url"],
    ["context_menu_share/macos.rs", "show_share_picker"],
    ["shared_folders/macos.rs", "share_folder_url"],
  ]) {
    const body = functionBody(read(`crates/app/src/${path}`), name);
    assert.doesNotMatch(body, /Rect::new\(\s*0(?:\.0+)?\s*,\s*0(?:\.0+)?\s*,/, path);
    assert.match(body, /\bshare_anchor\(/, path);
  }
});
