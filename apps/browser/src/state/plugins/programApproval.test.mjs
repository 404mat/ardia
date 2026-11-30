import assert from "node:assert/strict";
import { test } from "node:test";
const stub = await import("../../test-native/index.ts");
const { useBrowser } = await import("../browser/store.ts");
const { startPlugins } = await import("./start.ts");
const { usePlugins, consentShown } = await import("./store.ts");
const lifecycle = await import("./lifecycle.ts");
const programs = await import("./programs.ts");
const actions = await import("./actions.ts");
const { manifestHash } = await import("./appChecks.ts");
const { parsePluginRecords } = await import("./savedState.ts");
const { waitForInstall } = await import("./installWaiters.ts");
const { takePluginCounts } = await import("../telemetry/pluginCounts.ts");
const { setConsentPeriod } = await import("../telemetry/consentPeriod.ts");

const S = () => useBrowser.getState();
const P = () => usePlugins.getState();
const host = stub.pluginHost;
const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const settle = async () => {
  for (let i = 0; i < 8; i++) await tick();
};

const TOOL = JSON.stringify({ manifest: 1, name: "tool", title: "Tool", version: "1.0.0", programs: [{ name: "tool-cmd", path: "bin/tool" }] });
const OLD = JSON.stringify({ manifest: 1, name: "old", title: "Old", version: "1.0.0", programs: [{ name: "old-cmd", path: "bin/old" }] });
const PLAIN = JSON.stringify({ manifest: 1, name: "plain", title: "Plain", version: "1.0.0", permissions: ["tabs"] });
const DIGEST = host.payloadDigest;
const OTHER_DIGEST = "e".repeat(64);
const OLD_HASH = manifestHash(OLD, "7:7");

setConsentPeriod(true, "test-epoch");
S().hydrate({});
stub.shellNativeModules.ArdiaDocuments.writeDocument("plugins.json", JSON.stringify({ plugins: { old: { enabled: true, approved: OLD_HASH, values: {}, applied: {} } }, version: 1 }));
host.folders = [
  { name: "tool", status: "ok", text: TOOL, folderId: "5:5" },
  { name: "old", status: "ok", text: OLD, folderId: "7:7" },
  { name: "plain", status: "ok", text: PLAIN, folderId: "9:9" },
];
startPlugins();
(await import("./consentSurface.ts")).presentSettingsConsent();
await settle();
const launch = { sweeps: host.sweeps.map((s) => [...s]), links: host.links.map((l) => ({ ...l })), unlinks: host.unlinks.map((u) => ({ ...u })), counts: takePluginCounts() };

function reset() {
  host.links.length = 0;
  host.unlinks.length = 0;
  host.payloads.length = 0;
  host.linkResult = null;
  host.payloadResult = null;
  host.payloadDigest = DIGEST;
}

test("a plugin approved before Ardia checked its files has its commands taken off PATH at launch until it's reviewed", async () => {
  assert.deepEqual(launch.sweeps, [[]], "the launch sweep keeps no copy of a plugin without an approved digest");
  assert.equal(launch.links.find((l) => l.name === "old"), undefined, "nothing of it is linked");
  assert.deepEqual(launch.unlinks.filter((u) => u.name === "old"), [{ name: "old", programs: ["old-cmd"], remove: false }]);
  assert.equal(P().programs.old.state, "failed");
  assert.equal(P().programs.old.review, true);
  assert.equal(P().programs.old.reason, programs.NEEDS_APPROVAL);
  assert.ok(programs.canRelink(P().programs.old) && programs.needsProgramReview(P().programs.old));
  assert.ok(launch.counts.program_link_needs_approval >= 1);
  assert.deepEqual(programs.relinkOwnPrograms("old"), { ok: false, reason: programs.NEEDS_APPROVAL }, "a plugin can't relink itself past the review");
  programs.relinkPrograms("old");
  await settle();
  assert.equal(host.links.find((l) => l.name === "old"), undefined, "Try Again doesn't link it either");
  assert.equal(P().records.old.enabled, true, "the rest of the plugin stays on");
});

test("reviewing it reads its files, records their digest with the approval and links that copy", async () => {
  reset();
  actions.retryPluginPrograms("old");
  assert.equal(P().consent.name, "old");
  assert.equal(P().consent.payload, null);
  assert.equal(consentShown(P().consent), null, "the sheet waits for the digest");
  await settle();
  assert.deepEqual(host.payloads, [{ name: "old", folderId: "7:7" }]);
  assert.equal(P().consent.payload, DIGEST);
  assert.ok(lifecycle.enablePlugin("old", P().consent.hash));
  await settle();
  assert.deepEqual(P().records.old.programFiles, { approved: OLD_HASH, digest: DIGEST });
  assert.equal(host.links.at(-1).name, "old");
  assert.equal(host.links.at(-1).payload, DIGEST);
  assert.equal(P().programs.old.state, "linked");
});

test("the consent sheet for a plugin with commands opens only once its files are read, and confirming records them", async () => {
  reset();
  assert.ok(lifecycle.requestPluginConsent("tool"));
  assert.equal(P().consent.payload, null);
  assert.equal(P().consent.folderId, "5:5");
  assert.equal(consentShown(P().consent), null);
  assert.equal(lifecycle.enablePlugin("tool", P().consent.hash), false, "it can't be approved before the files are read");
  assert.equal(lifecycle.requestPluginConsent("plain"), false, "and it holds the slot while they're read");
  await settle();
  assert.equal(P().consent.payload, DIGEST);
  assert.equal(consentShown(P().consent), P().consent);
  const hash = P().consent.hash;
  assert.ok(lifecycle.enablePlugin("tool", hash));
  await settle();
  assert.deepEqual(P().records.tool.programFiles, { approved: hash, digest: DIGEST });
  assert.equal(host.links.at(-1).payload, DIGEST);
  assert.ok(lifecycle.disablePlugin("tool"));
  await settle();
});

test("a plugin with no commands is asked about at once and records no digest", async () => {
  reset();
  assert.ok(lifecycle.requestPluginConsent("plain"));
  assert.equal(P().consent.payload, undefined);
  assert.ok(consentShown(P().consent));
  assert.ok(lifecycle.enablePlugin("plain", P().consent.hash));
  assert.deepEqual(host.payloads, []);
  assert.equal(P().records.plain.programFiles, undefined);
  assert.ok(lifecycle.disablePlugin("plain"));
});

test("files Ardia can't read close the sheet and say why", async () => {
  reset();
  host.payloadResult = { ok: false, reason: "bin/tool is a link; a plugin's programs may not contain links" };
  const done = waitForInstall("tool");
  assert.ok(lifecycle.requestPluginConsent("tool"));
  await settle();
  assert.equal(P().consent, null);
  assert.deepEqual(await done, { ok: false, reason: "Ardia couldn't check its files: bin/tool is a link; a plugin's programs may not contain links" });
});

test("files read from another plugin.json or another folder close the sheet", async () => {
  for (const read of [
    { ok: true, folderId: "5:5", approved: "f".repeat(64), digest: DIGEST },
    { ok: true, folderId: "5:6", approved: manifestHash(TOOL, "5:5"), digest: DIGEST },
    { ok: true, folderId: "5:5", approved: manifestHash(TOOL, "5:5"), digest: "not a digest" },
  ]) {
    reset();
    host.payloadResult = read;
    const done = waitForInstall("tool");
    assert.ok(lifecycle.requestPluginConsent("tool"));
    await settle();
    assert.equal(P().consent, null, JSON.stringify(read));
    assert.deepEqual(await done, { ok: false, reason: lifecycle.CONSENT_CHANGED });
  }
});

test("files that change while the sheet is open close it on the next scan", async () => {
  reset();
  const done = waitForInstall("tool");
  assert.ok(lifecycle.requestPluginConsent("tool"));
  await settle();
  assert.equal(P().consent.payload, DIGEST);
  host.payloadDigest = OTHER_DIGEST;
  await lifecycle.rescanPlugins();
  await settle();
  assert.equal(P().consent, null);
  assert.deepEqual(await done, { ok: false, reason: lifecycle.CONSENT_CHANGED });
});

test("a scan that finds the same files leaves the sheet open", async () => {
  reset();
  assert.ok(lifecycle.requestPluginConsent("tool"));
  await settle();
  await lifecycle.rescanPlugins();
  await settle();
  assert.equal(P().consent?.payload, DIGEST);
  assert.ok(lifecycle.dismissPluginConsent("tool"));
});

test("a folder replaced while its files are read closes the sheet", async () => {
  reset();
  let release;
  host.payloadGate = new Promise((resolve) => (release = resolve));
  const done = waitForInstall("tool");
  assert.ok(lifecycle.requestPluginConsent("tool"));
  host.folders = host.folders.map((f) => (f.name === "tool" ? { ...f, folderId: "5:6" } : f));
  await lifecycle.rescanPlugins();
  release();
  host.payloadGate = Promise.resolve();
  await settle();
  assert.equal(P().consent, null);
  assert.deepEqual(await done, { ok: false, reason: lifecycle.CONSENT_CHANGED });
  host.folders = host.folders.map((f) => (f.name === "tool" ? { ...f, folderId: "5:5" } : f));
  await lifecycle.rescanPlugins();
  await settle();
});

test("files native finds changed since the approval ask for a review instead of a retry", async () => {
  reset();
  takePluginCounts();
  host.linkResult = { ok: false, reason: "its files changed since you approved it", needsApproval: true };
  assert.deepEqual(programs.relinkOwnPrograms("old"), { ok: true });
  await settle();
  assert.equal(host.links.at(-1).payload, DIGEST, "the recorded digest is sent, never one read again from the folder");
  assert.equal(host.payloads.length, 0);
  assert.deepEqual(P().programs.old, { state: "failed", hash: OLD_HASH, reason: "its files changed since you approved it", review: true });
  assert.equal(takePluginCounts().program_link_needs_approval, 1);
  const tries = host.links.length;
  await lifecycle.rescanPlugins();
  await settle();
  assert.equal(host.links.length, tries, "a scan doesn't copy the refused files again");
  host.linkResult = null;
  host.payloadDigest = OTHER_DIGEST;
  actions.retryPluginPrograms("old");
  await settle();
  assert.ok(lifecycle.enablePlugin("old", P().consent.hash));
  await settle();
  assert.deepEqual(P().records.old.programFiles, { approved: OLD_HASH, digest: OTHER_DIGEST }, "the review records the files as they are now");
  assert.equal(host.links.at(-1).payload, OTHER_DIGEST);
  assert.equal(P().programs.old.state, "linked");
});

test("a saved digest is kept only beside the approval it was recorded with", () => {
  const doc = (programFiles, approved = OLD_HASH) => JSON.stringify({ version: 1, plugins: { old: { enabled: true, approved, values: {}, applied: {}, programFiles } } });
  assert.deepEqual(parsePluginRecords(doc({ approved: OLD_HASH, digest: DIGEST })).old.programFiles, { approved: OLD_HASH, digest: DIGEST });
  for (const bad of [{ approved: "a".repeat(64), digest: DIGEST }, { approved: OLD_HASH, digest: "D".repeat(64) }, { approved: OLD_HASH, digest: DIGEST.slice(1) }, { approved: OLD_HASH }, "x", null]) {
    assert.equal(parsePluginRecords(doc(bad)).old.programFiles, undefined, JSON.stringify(bad));
  }
  assert.equal(programs.programsKeptAtLaunch({ order: ["old"], listings: P().listings, records: { old: { ...P().records.old, programFiles: { approved: "a".repeat(64), digest: DIGEST } } } }).length, 0, "a digest recorded for another approval doesn't keep its copy");
});

test("Confirm is held while a scan reads the files again, and only the files it read can be approved", async () => {
  const { confirmConsentAs } = await import("./consentSurface.ts");
  for (const digest of [DIGEST, OTHER_DIGEST]) {
    reset();
    assert.ok(lifecycle.requestPluginConsent("tool"));
    await settle();
    const id = P().consent.id;
    let release;
    host.payloadGate = new Promise((resolve) => (release = resolve));
    await lifecycle.rescanPlugins();
    assert.equal(typeof P().consent?.checking, "number", "the sheet knows a read is in flight");
    assert.equal(lifecycle.confirmConsentRequest(id), false);
    assert.equal(confirmConsentAs("settings", id), false);
    assert.equal(P().consent?.id, id, "a confirm during the read leaves the sheet open");
    host.payloadDigest = digest;
    release();
    host.payloadGate = Promise.resolve();
    await settle();
    if (digest === DIGEST) {
      assert.equal(P().consent?.checking, undefined);
      assert.ok(confirmConsentAs("settings", id), "the same files can be approved once they're read");
      await settle();
      assert.equal(P().records.tool.programFiles.digest, DIGEST);
      assert.ok(lifecycle.disablePlugin("tool"));
      await settle();
    } else {
      assert.equal(P().consent, null, "files that changed under the read close the sheet");
      assert.notEqual(P().records.tool?.programFiles?.digest, OTHER_DIGEST);
    }
  }
});

test("commands go on PATH only after the approval that covers them is saved", async () => {
  reset();
  assert.ok(lifecycle.requestPluginConsent("tool"));
  await settle();
  stub.refusedSaves.of.add("plugins.json");
  try {
    assert.ok(lifecycle.enablePlugin("tool", P().consent.hash));
    await settle();
  } finally {
    stub.refusedSaves.of.delete("plugins.json");
  }
  assert.equal(host.links.find((l) => l.name === "tool"), undefined, "an unsaved approval links nothing");
  assert.equal(P().programs.tool.state, "failed");
  programs.relinkPrograms("tool");
  await settle();
  assert.equal(host.links.at(-1)?.name, "tool", "once plugins.json saves, Try Again links it");
  assert.ok(lifecycle.disablePlugin("tool"));
  await settle();
});

test("Review… that can't read the files says why in Settings", async () => {
  reset();
  host.linkResult = { ok: false, reason: "its files changed since you approved it", needsApproval: true };
  assert.deepEqual(programs.relinkOwnPrograms("old"), { ok: true });
  await settle();
  host.linkResult = null;
  host.payloadResult = { ok: false, reason: "bin/old is a link; a plugin's programs may not contain links" };
  actions.retryPluginPrograms("old");
  await settle();
  assert.equal(P().consent, null);
  assert.equal(P().programs.old.reason, "Ardia couldn't check its files: bin/old is a link; a plugin's programs may not contain links");
  assert.ok(programs.needsProgramReview(P().programs.old), "Review… stays offered");
  host.payloadResult = null;
  assert.ok(lifecycle.requestPluginConsent("plain"));
  actions.retryPluginPrograms("old");
  assert.equal(P().programs.old.reason, lifecycle.ALREADY_ASKING);
  assert.ok(lifecycle.dismissPluginConsent("plain"));
});
