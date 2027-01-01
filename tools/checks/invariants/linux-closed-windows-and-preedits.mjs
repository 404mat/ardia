import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read, rust } from "../../../scripts/lib/gpui-source.mjs";

const linux = "third_party/gpui/gpui_linux/src";
const source = (path) => production(read(`${linux}/linux/${path}`));
const unkept = /(?<=[;{}]\s*)\b[\w.]+(?:\s*\.\w+)*\s*\.(?:get|create|lock|confine)_\w+\([^;{}]*\bqh\b[^;{}]*\);/g;

test("a Wayland object is never made without keeping it to destroy (#20389)", () => {
  assert.equal([..."{ manager.get_fractional_scale(&surface, &globals.qh, surface.id()); }".matchAll(unkept)].length, 1);
  for (const path of rust(linux)) {
    assert.deepEqual([...production(read(path)).matchAll(unkept)].map(([made]) => made), [], `${path}: dropping a proxy sends no destroy`);
  }
});

test("a closed Wayland window takes its surface's objects with it (#20389)", () => {
  const window = source("wayland/window.rs");
  const drop = window.slice(window.indexOf("impl Drop for WaylandWindow {"));
  assert.match(functionBody(drop, "drop"), /destroy_surface\(\s*&state\.surface,\s*state\.viewport\.as_ref\(\),\s*state\.fractional_scale\.as_ref\(\),?\s*\);/);
  assert.match(functionBody(window.slice(window.indexOf("impl WaylandWindowState {")), "new"), /Err\(error\) => \{[\s\S]*destroy_surface\(&surface, viewport\.as_ref\(\), fractional_scale\.as_ref\(\)\);/);
});

test("closing the focused Wayland window ends its key repeat (#20389)", () => {
  const body = functionBody(source("wayland/client.rs"), "drop_window");
  assert.match(body, /forget_closed_focus\(\s*&mut state\.keyboard_focused_window,\s*&mut state\.repeat,/);
  assert.doesNotMatch(body, /keyboard_focused_window\.take\(\)/);
});

test("Linux input methods mark text only through ImeInput (#20389)", () => {
  const elsewhere = rust(linux).filter((path) => !path.endsWith("/linux/keyboard.rs") && production(read(path)).includes(".replace_and_mark_text_in_range("));
  assert.deepEqual(elsewhere, [], "use ImeInput::Preedit, which keeps a selection when the preedit is empty");
  assert.match(source("wayland/client.rs"), /Event::PreeditString \{[^}]*\} => \{\s*state\.composing = text\.as_deref\(\)\.is_some_and\(\|text\| !text\.is_empty\(\)\);/);
});

test("an X11 commit, preedit, press and returned key all reach XimComposition (#20389)", () => {
  const client = source("x11/client.rs");
  assert.match(functionBody(client, "xim_handle_commit"), /xim_composition\.commit\(text\)/);
  assert.match(functionBody(client, "xim_handle_preedit"), /xim_composition\.preedit\(text\)/);
  assert.match(functionBody(client, "handle_xim_callback_event"), /Event::KeyPress\(key\) = &event \{[^}]*xim_composition\.key_returned\(key\.time\)/);
  assert.match(client, /handler\.window == window\.x_window\);\s*if pressed_composing_window \{\s*state\.xim_composition\.keep_on_press\(event\.time\);\s*\}\s*drop\(state\);\s*self\.reset_ime\(\);/);
});
