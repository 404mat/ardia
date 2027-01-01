import assert from "node:assert/strict";
import { test } from "node:test";
import { app, engine, files, functionBody, production, read, withoutComments } from "../../../scripts/lib/gpui-source.mjs";

const RUST_WRITE = /\bsetLevel(?::|\()[^\]\n;]*/g;
const OBJC_WRITE = /\bsetLevel:(?!\))[^\]\n;]*|\.level\s*=(?!=)\s*[^;\n]*/g;
const POPUPS = `${engine}/macos/pip/ArdiaPiPController+Workspaces.mm`;

const WRITES = {
  [`${app}/host_window/macos.rs`]: ["setLevel: level"],
  [`${app}/meadow/macos.rs`]: ["setLevel: meadow::COVER_LEVEL"],
  [`${app}/recorder/macos.rs`]: ["setLevel: level"],
  [`${engine}/macos/bridge.mm`]: [".level = window.level"],
  [POPUPS]: [".level = opener.level", ".level = NSNormalWindowLevel"],
  [`${engine}/macos/pip/ArdiaPiPController.mm`]: [".level = keepOnTop ? NSFloatingWindowLevel : NSNormalWindowLevel"],
  [`${engine}/macos/pip/ArdiaPiPZoom.mm`]: [".level = window.level"],
  [`${engine}/macos/sheets/kept_panels.mm`]: [".level = NSModalPanelWindowLevel"],
};

const levelWrites = (path, text) =>
  path.endsWith(".rs") ? (production(text).match(RUST_WRITE) ?? []) : (withoutComments(text, path).match(OBJC_WRITE) ?? []);

test("a window raised above other apps is marked so Mission Control still shows it", () => {
  assert.deepEqual(levelWrites("a.rs", "let _: () = msg_send![ns, setLevel: FLOATING_LEVEL];"), ["setLevel: FLOATING_LEVEL"]);
  assert.deepEqual(levelWrites("a.rs", "window.setLevel(3);"), ["setLevel(3)"]);
  assert.deepEqual(levelWrites("a.mm", "popup.level = 3; [popup setLevel:3]; if (a.level == b.level) @selector(setLevel:);"), [".level = 3", "setLevel:3"]);

  const found = Object.fromEntries(
    files("crates", (path) => /\.(?:rs|mm|m)$/.test(path))
      .map((path) => [path, levelWrites(path, read(path))])
      .filter(([, writes]) => writes.length),
  );
  assert.deepEqual(
    found,
    WRITES,
    "Mission Control hides a window above the normal level unless it is marked managed: raise it with ns_set_level (Rust) or FloatWithOpener (ObjC++), or list here a write that lowers it or an overlay that should be hidden there",
  );
  assert.match(functionBody(production(read(`${app}/host_window/macos.rs`)), "ns_set_level"), /setLevel: level[\s\S]*managed_behavior\(behavior\)[\s\S]*setCollectionBehavior: managed/);
  assert.match(read(POPUPS), /void FloatWithOpener\([^}]*popup\.level = opener\.level;[^}]*NSWindowCollectionBehaviorManaged;[^}]*popup\.collectionBehavior = managed;/);
});
