import assert from "node:assert/strict";
import { test } from "node:test";

globalThis.__DEV__ = false;
const stub = await import("../../test-native/index.ts");
globalThis.fetch = async () => ({ status: 503 });
const client = await import("../telemetry/client.ts");
const { useMedia } = await import("../media/media.ts");
const { recordSelectionByApp, judgeStripSelection, heldSwitchCount, takeStripBounceCounts: takeAll } = await import("./stripBounce.ts");
const takeStripBounceCounts = () => {
  const { strip_bounces_back, strip_bounces_back_pip, strip_bounces_back_native_press, strip_bounces_elsewhere } = takeAll();
  return { strip_bounces_back, strip_bounces_back_pip, strip_bounces_back_native_press, strip_bounces_elsewhere };
};

const state = (selected, extra = {}) => ({
  windows: { w1: { id: "w1", profileId: "default", activeTabIds: { default: selected } } },
  tabs: { video: { id: "video", pin: { as: "tile" } }, notes: { id: "notes", pin: null }, other: { id: "other", pin: null } },
  ...extra,
});
const sharing = () => {
  client.loadChoice();
  client.setSharing(true, "onboarding");
  takeStripBounceCounts();
};
const loggedBounces = async () => {
  await client.saveQueueNow();
  const saved = JSON.parse(stub.docs.get("telemetry-queue.json") ?? '{"logs":[]}');
  return (saved.logs ?? []).filter((l) => /tab strip selected/.test(JSON.stringify(l)));
};

test("Chromium's strip taking the window back to the tab just left within 2 s counts as a bounce, with its flags", async () => {
  sharing();
  useMedia.setState({ pipOpen: { video: "video" } });
  recordSelectionByApp(state("video"), state("notes"), client.consentToken(), 1000);
  judgeStripSelection(state("notes"), state("video"), 1800);
  assert.deepEqual(takeStripBounceCounts(), { strip_bounces_back: 1, strip_bounces_back_pip: 1, strip_bounces_back_native_press: 0, strip_bounces_elsewhere: 0 });
  const logs = await loggedBounces();
  assert.equal(logs.length, 1);
  assert.match(JSON.stringify(logs[0]), /"ms"[^}]*800/);
  assert.match(JSON.stringify(logs[0]), /"tile"[^}]*true/);
  useMedia.setState({ pipOpen: {} });
});

test("a strip change later than 2 s, or one not following a switch, is not a bounce", () => {
  sharing();
  recordSelectionByApp(state("video"), state("notes"), client.consentToken(), 1000);
  judgeStripSelection(state("notes"), state("video"), 3500);
  judgeStripSelection(state("video"), state("notes"), 3600);
  assert.deepEqual(takeStripBounceCounts(), { strip_bounces_back: 0, strip_bounces_back_pip: 0, strip_bounces_back_native_press: 0, strip_bounces_elsewhere: 0 });
});

test("the strip picking a third tab right after a switch counts apart, and each switch is judged once", () => {
  sharing();
  recordSelectionByApp(state("video"), state("notes"), client.consentToken(), 1000);
  judgeStripSelection(state("notes"), state("other"), 1200);
  judgeStripSelection(state("other"), state("video"), 1300);
  assert.deepEqual(takeStripBounceCounts(), { strip_bounces_back: 0, strip_bounces_back_pip: 0, strip_bounces_back_native_press: 0, strip_bounces_elsewhere: 1 });
});

test("nothing is counted while sharing is off", () => {
  client.setSharing(false, "settings");
  recordSelectionByApp(state("video"), state("notes"), client.consentToken(), 1000);
  judgeStripSelection(state("notes"), state("video"), 1100);
  assert.deepEqual(takeStripBounceCounts(), { strip_bounces_back: 0, strip_bounces_back_pip: 0, strip_bounces_back_native_press: 0, strip_bounces_elsewhere: 0 });
});

test("a switch is kept for its 2 s hold and then forgotten, and so is one whose window closed", () => {
  const T = 1e15;
  const win = (id, selected) => ({ id, profileId: "default", activeTabIds: { default: selected } });
  const two = (a, b) => ({ windows: { w1: win("w1", a), w2: win("w2", b) }, tabs: {} });
  const one = (a) => ({ windows: { w1: win("w1", a) }, tabs: {} });
  judgeStripSelection(two("a", "c"), two("a", "c"), T);
  assert.equal(heldSwitchCount(), 0, "nothing is left from the tests above");
  recordSelectionByApp(two("a", "c"), two("b", "d"), client.consentToken(), T);
  assert.equal(heldSwitchCount(), 2);
  judgeStripSelection(two("b", "d"), two("a", "d"), T + 500);
  assert.equal(heldSwitchCount(), 2, "a judged switch stays while the hold can still use it");
  judgeStripSelection(two("a", "d"), one("a"), T + 600);
  assert.equal(heldSwitchCount(), 1, "the closed window's switch goes");
  judgeStripSelection(one("a"), one("a"), T + 3000);
  assert.equal(heldSwitchCount(), 0, "an expired switch goes");
});
