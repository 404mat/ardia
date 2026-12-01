import assert from "node:assert/strict";
import { test } from "node:test";
import { appIconSetting } from "./settingsSnapshot.ts";

test("the daily snapshot says whether Finder shows the picked app icon, and only with a known answer", () => {
  assert.deepEqual(appIconSetting("plum", "picked"), { setting_app_icon: "plum", default_app_icon: "default", app_icon_on_bundle: "picked" });
  assert.deepEqual(appIconSetting("mono-flat", "missing"), { setting_app_icon: "mono-flat", default_app_icon: "default", app_icon_on_bundle: "missing" });
  assert.deepEqual(appIconSetting("default", "default"), { setting_app_icon: "default", default_app_icon: "default", app_icon_on_bundle: "default" });
  assert.deepEqual(appIconSetting("plum", "other"), { setting_app_icon: "plum", default_app_icon: "default", app_icon_on_bundle: "other" });
  assert.deepEqual(appIconSetting("plum", null), { setting_app_icon: "plum", default_app_icon: "default" });
  assert.deepEqual(appIconSetting("plum", "/Applications/Ardia.app"), { setting_app_icon: "plum", default_app_icon: "default" });
  assert.deepEqual(appIconSetting(null, "picked"), {});
});
