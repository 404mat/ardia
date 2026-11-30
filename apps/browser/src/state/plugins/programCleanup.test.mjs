import assert from "node:assert/strict";
import { test } from "node:test";
const stub = await import("../../test-native/index.ts");
const { useBrowser } = await import("../browser/store.ts");
const { startPlugins } = await import("./start.ts");
const { usePlugins } = await import("./store.ts");
const programs = await import("./programs.ts");
const { manifestHash } = await import("./appChecks.ts");
const { setConsentPeriod } = await import("../telemetry/consentPeriod.ts");

const P = () => usePlugins.getState();
const host = stub.pluginHost;
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const settle = async () => {
  for (let i = 0; i < 16; i++) await tick();
};

const OLD = JSON.stringify({ manifest: 1, name: "old", title: "Old", version: "1.0.0", programs: [{ name: "old-cmd", path: "bin/old" }] });

programs.CLEANUP_RETRY.delayMs = 0;
programs.CLEANUP_RETRY.tries = 3;
setConsentPeriod(true, "test-epoch");
useBrowser.getState().hydrate({});
stub.shellNativeModules.ArdiaDocuments.writeDocument("plugins.json", JSON.stringify({ plugins: { old: { enabled: true, approved: manifestHash(OLD, "7:7"), values: {}, applied: {} } }, version: 1 }));
host.folders = [{ name: "old", status: "ok", text: OLD, folderId: "7:7" }];
host.sweepResult = { ok: false, reason: "its program folder couldn't be locked" };
host.unlinkResult = { ok: false, reason: "its commands couldn't be taken off PATH" };
startPlugins();
await settle();

test("a launch sweep native couldn't finish is tried again, up to its limit", () => {
  assert.equal(host.sweeps.length, programs.CLEANUP_RETRY.tries, "each failed sweep is tried again until the limit");
  assert.ok(host.sweeps.every((s) => s.length === 0));
});

test("an unreviewed plugin whose commands couldn't come off PATH says so and is tried again", async () => {
  const tries = host.unlinks.filter((u) => u.name === "old").length;
  assert.equal(tries, programs.CLEANUP_RETRY.tries);
  assert.equal(P().programs.old.reason, programs.STILL_ON_PATH);
  assert.ok(programs.needsProgramReview(P().programs.old));
  host.unlinkResult = null;
  host.sweepResult = null;
  programs.relinkPrograms("old");
  await settle();
  assert.equal(host.unlinks.filter((u) => u.name === "old").length, tries, "Try Again is still Review…, not another unlink");
});
