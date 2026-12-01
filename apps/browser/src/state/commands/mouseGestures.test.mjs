import assert from "node:assert/strict";
import { test } from "node:test";
const { useBrowser } = await import("../browser/store.ts");
const { settingsSnapshot } = await import("../telemetry/settingsSnapshot.ts");
const { isConfigSettingKey } = await import("../settings/configAllowlist.ts");
const { SETTING_SPECS } = await import("../settings/settings.ts");
await import("../../test-native/index.ts");

const S = () => useBrowser.getState();

test("mouse gestures are off until turned on, and the setting keeps its value", () => {
  S().hydrate({});
  assert.equal(S().settings.mouseGestures, false);
  S().updateSettings({ mouseGestures: true });
  assert.equal(S().settings.mouseGestures, true);
  S().updateSettings({ mouseGestures: false });
  assert.equal(S().settings.mouseGestures, false);
});

test("the setting syncs, can be set from the config file and is in the daily snapshot", () => {
  assert.equal(SETTING_SPECS.mouseGestures.synced, true);
  assert.ok(isConfigSettingKey("mouseGestures"));
  assert.equal(settingsSnapshot({ ...S().settings, mouseGestures: true }).setting_mouseGestures, "true");
  assert.equal(settingsSnapshot({ ...S().settings, mouseGestures: false }).default_mouseGestures, "false");
});
