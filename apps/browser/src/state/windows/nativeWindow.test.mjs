import assert from "node:assert/strict";
import { test } from "node:test";

const { windows } = await import("../../test-native/index.ts");
const { setTrafficLightsCenter } = await import("./nativeWindow.ts");

test("a new layout can place traffic lights before the old layout's clear runs", async () => {
  const id = "layout-handoff";
  windows.open.set(id, {});

  await setTrafficLightsCenter(id, [25, 30]);
  const clear = setTrafficLightsCenter(id, null);
  assert.deepEqual(windows.open.get(id)?.trafficLightsCenter, [25, 30]);
  await setTrafficLightsCenter(id, [25, 20]);
  await clear;
  assert.deepEqual(windows.open.get(id)?.trafficLightsCenter, [25, 20]);

  await setTrafficLightsCenter(id, null);
  assert.equal(windows.open.get(id)?.trafficLightsCenter, null);
  windows.open.delete(id);
});
