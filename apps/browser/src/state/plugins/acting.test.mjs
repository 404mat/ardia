import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { after, test } from "node:test";
await import("../../test-native/index.ts");
globalThis.fetch = async () => ({ status: 503 });
const telemetryClient = await import("../telemetry/client.ts");
telemetryClient.loadChoice();
telemetryClient.setSharing(true, "settings");
after(() => telemetryClient.setSharing(false, "settings"));
const { useBrowser } = await import("../browser/store.ts");
const acting = await import("./acting.ts");
const { takePluginCounts } = await import("../telemetry/pluginCounts.ts");

const S = () => useBrowser.getState();
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const settle = async () => {
  for (let i = 0; i < 6; i++) await tick();
};
const AI = { plugin: "helper", run: 3 };
const OTHER = { plugin: "other", run: 9 };

let wallNow = 1_000_000;
const pending = new Map();
let nextTimer = 0;
acting.actingTimersForTests({
  now: () => wallNow,
  setTimeout: (fn, ms) => {
    const id = ++nextTimer;
    pending.set(id, { fn, at: wallNow + ms });
    return id;
  },
  clearTimeout: (id) => void pending.delete(id),
});
const advance = async (ms) => {
  wallNow += ms;
  for (const [id, timer] of [...pending].sort((a, b) => a[1].at - b[1].at))
    if (timer.at <= wallNow && pending.delete(id)) timer.fn();
  await settle();
};

const pushes = [];
let answer = () => true;
const nativePush = (tabs) => {
  const sent = [...tabs].sort();
  pushes.push(sent);
  return Promise.resolve(answer(sent));
};
const lastPush = () => pushes.at(-1);

let tabA = "";
let tabB = "";

test("with no native confirmation registered on the Mac, an act is refused and nothing is held", async () => {
  S().hydrate({});
  const windowId = S().createWindow({ url: "https://a.example/" });
  tabA = S().windows[windowId].tabIds[0];
  tabB = S().newTab(windowId, "https://b.example/");
  takePluginCounts();
  const grant = await acting.acquireActLease(AI, tabA);
  assert.deepEqual(grant, { ok: false, reason: "unconfirmed" });
  assert.equal(acting.pluginActingOn(tabA), false);
  assert.equal(takePluginCounts().plugin_act_lease_refusals, 1);
  acting.onPluginActing(nativePush, { confirms: true });
  assert.ok((await acting.acquireActLease(AI, tabA)).ok);
  assert.equal(takePluginCounts().plugin_act_leases, 1);
  await acting.releaseAllActLeases();
  pushes.length = 0;
});

test("a lease is granted only once native confirms the tab is held, and the tab counts as acting from the first push", async () => {
  let release;
  answer = () => new Promise((resolve) => (release = resolve));
  const asked = acting.acquireActLease(AI, tabA);
  await settle();
  assert.deepEqual(lastPush(), [tabA], "native hears of the tab before the lease exists");
  assert.equal(acting.pluginActingOn(tabA), true, "the key is suppressed while the push is in flight");
  let granted = null;
  void asked.then((g) => (granted = g));
  await settle();
  assert.equal(granted, null, "the lease waits for native");
  release(true);
  answer = () => true;
  granted = await asked;
  assert.equal(granted.ok, true);
  assert.equal(acting.actLeaseLive(granted.lease, AI), true);
  assert.equal(acting.actLeaseLive(granted.lease, OTHER), false, "a lease belongs to the run that took it");
  assert.equal(await acting.releaseActLease(granted.lease, OTHER), false, "another plugin can't end it");
  assert.equal(await acting.releaseActLease(granted.lease, AI), true);
  assert.deepEqual(lastPush(), []);
  assert.equal(acting.pluginActingOn(tabA), false);
});

test("an act whose push fails or times out is refused, and native is told the tab is free again", async () => {
  answer = () => false;
  const refused = await acting.acquireActLease(AI, tabA);
  assert.deepEqual(refused, { ok: false, reason: "unconfirmed" });
  assert.equal(acting.pluginActingOn(tabA), false);
  answer = () => true;
  await advance(500);
  assert.deepEqual(lastPush(), [], "the retry pushes the set without the refused tab");

  answer = () => new Promise(() => {});
  const timedOut = acting.acquireActLease(AI, tabA);
  await settle();
  await advance(2000);
  assert.deepEqual(await timedOut, { ok: false, reason: "unconfirmed" }, "a push native never answers counts as refused");
  answer = () => true;
  await advance(30_000);
  assert.deepEqual(lastPush(), []);

  answer = () => {
    throw new Error("bridge gone");
  };
  assert.deepEqual(await acting.acquireActLease(AI, tabA), { ok: false, reason: "unconfirmed" }, "a push that throws is refused");
  answer = () => true;
  await advance(30_000);
  assert.equal(acting.pluginActingOn(tabA), false);
});

test("two leases on one tab keep it held until the last one ends", async () => {
  const first = await acting.acquireActLease(AI, tabA);
  const second = await acting.acquireActLease(OTHER, tabA);
  assert.ok(first.ok && second.ok);
  assert.deepEqual(lastPush(), [tabA]);
  await acting.releaseActLease(first.lease, AI);
  assert.equal(acting.pluginActingOn(tabA), true);
  assert.deepEqual(lastPush(), [tabA]);
  await acting.releaseActLease(second.lease, OTHER);
  assert.equal(acting.pluginActingOn(tabA), false);
  assert.deepEqual(lastPush(), []);
});

test("releasing stops the plugin's ability to act before native hears the tab is free", async () => {
  const grant = await acting.acquireActLease(AI, tabB);
  let liveAtPush = null;
  answer = () => ((liveAtPush = acting.actLeaseLive(grant.lease, AI)), true);
  await acting.releaseActLease(grant.lease, AI);
  answer = () => true;
  assert.equal(liveAtPush, false);
});

test("a lease ends when it expires, when its plugin stops and when its tab closes", async () => {
  const timed = await acting.acquireActLease(AI, tabA, { seconds: 5 });
  assert.equal(timed.until, wallNow + 5000);
  await advance(4999);
  assert.equal(acting.actLeaseLive(timed.lease), true);
  await advance(1);
  assert.equal(acting.actLeaseLive(timed.lease), false);
  assert.equal(acting.pluginActingOn(tabA), false);
  assert.deepEqual(lastPush(), []);

  const capped = await acting.acquireActLease(AI, tabA, { seconds: 10_000 });
  assert.equal(capped.until, wallNow + acting.ACT_LEASE_MAX_S * 1000, "a lease lasts at most five minutes");
  await acting.acquireActLease(OTHER, tabB);
  await acting.releaseActLeasesOf(AI.plugin);
  assert.equal(acting.pluginActingOn(tabA), false);
  assert.equal(acting.pluginActingOn(tabB), true, "another plugin's lease stays");
  assert.deepEqual(lastPush(), [tabB]);

  S().closeTab(tabB);
  await settle();
  assert.equal(acting.pluginActingOn(tabB), false);
  assert.deepEqual(lastPush(), []);
});

test("a lease is refused for a closed tab, a run that ended while native confirmed, and past the caps", async () => {
  assert.deepEqual(await acting.acquireActLease(AI, "no-such-tab"), { ok: false, reason: "noTab" });
  assert.deepEqual(await acting.acquireActLease(AI, tabA, { stillLive: () => false }), { ok: false, reason: "ended" });
  let live = true;
  answer = () => ((live = false), true);
  assert.deepEqual(await acting.acquireActLease(AI, tabA, { stillLive: () => live }), { ok: false, reason: "ended" });
  answer = () => true;
  await settle();
  assert.equal(acting.pluginActingOn(tabA), false);
  assert.deepEqual(lastPush(), []);

  const held = [];
  for (let i = 0; i < acting.ACT_LEASES_PER_PLUGIN; i++) held.push(await acting.acquireActLease(AI, tabA));
  assert.ok(held.every((g) => g.ok));
  assert.deepEqual(await acting.acquireActLease(AI, tabA), { ok: false, reason: "tooMany" });
  await acting.releaseAllActLeases();
  assert.equal(acting.pluginActingOn(tabA), false);
});

test("process.ts ends a plugin's leases whenever its process stops or restarts", () => {
  const source = readFileSync(new URL("./process.ts", import.meta.url), "utf8");
  assert.match(source, /const stopped = \(name: string\) => \{\n  void releaseActLeasesOf\(name\);/);
});
