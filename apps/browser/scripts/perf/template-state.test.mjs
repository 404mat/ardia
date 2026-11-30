import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { componentsMismatch, componentsState, sidesProblems, STARTUP_COMPONENTS, templateProblems, templateSizes, waitForStartupComponents } from "./template-state.mjs";
import { UBO_ID, uboSettled, uboSignature } from "./ubo-cache.mjs";

const withData = (fn) => async () => {
  const data = mkdtempSync(join(tmpdir(), "bench-template-"));
  try {
    await fn(data);
  } finally {
    rmSync(data, { recursive: true, force: true });
  }
};

const install = (data, folder, version) => {
  mkdirSync(join(data, "Chromium", folder, version), { recursive: true });
  writeFileSync(join(data, "Chromium", folder, version, "manifest.json"), "{}");
};

const idOf = (folder) => Object.keys(STARTUP_COMPONENTS).find((id) => STARTUP_COMPONENTS[id] === folder);

const answer = (data, ...folders) =>
  writeFileSync(join(data, "Chromium", "Local State"), JSON.stringify({ updateclientdata: { apps: Object.fromEntries(folders.map((f) => [idOf(f), { dlrc: 7263, pv: "0" }])) } }));

const MB = 1048576;
const good = { sizes: { uboStoreMB: 34.6, uboBlobsMB: 21.2, uboLogMB: 0.004 }, components: { CertificateRevocation: { version: "10918", checked: true } } };

test("components settle only when each is installed: the updater's answer alone, written before its downloads, doesn't count", withData((data) => {
  mkdirSync(join(data, "Chromium", "CertificateRevocation"), { recursive: true });
  assert.equal(componentsState(data).settled, false);
  install(data, "CertificateRevocation", "10918");
  install(data, "PKIMetadata", "1839");
  answer(data, "SSLErrorAssistant", "SafetyTips", "Crowd Deny");
  const answered = componentsState(data);
  assert.equal(answered.settled, false);
  assert.deepEqual(answered.components.SSLErrorAssistant, { version: null, checked: true });
  mkdirSync(join(data, "Chromium", "SSLErrorAssistant", "7"), { recursive: true });
  assert.equal(componentsState(data).settled, false);
  install(data, "SSLErrorAssistant", "7");
  install(data, "SafetyTips", "3121");
  assert.equal(componentsState(data).settled, false);
  install(data, "Crowd Deny", "2025.11.3.1");
  assert.equal(componentsState(data).settled, true);
}));

test("a build that never asks for Safety Tips or Crowd Deny settles on the three it does ask for, once the updater has answered", withData(async (data) => {
  install(data, "CertificateRevocation", "10918");
  install(data, "PKIMetadata", "1839");
  install(data, "SSLErrorAssistant", "7");
  assert.equal(componentsState(data).settled, false, "no updater answer yet: Safety Tips and Crowd Deny may still be coming");
  answer(data, "CertificateRevocation", "PKIMetadata", "SSLErrorAssistant");
  const older = componentsState(data);
  assert.equal(older.settled, true);
  assert.deepEqual(older.components.SafetyTips, { version: null, checked: false });
  const waited = await waitForStartupComponents({ dataDir: data, launchedAt: Date.now(), deadlineMs: 50, pollMs: 10 });
  assert.equal(waited.settled, true);
  assert.deepEqual(templateProblems({ ...good, components: older.components }), []);
  answer(data, "CertificateRevocation", "PKIMetadata", "SSLErrorAssistant", "SafetyTips");
  assert.equal(componentsState(data).settled, false, "once this build asks for Safety Tips it has to install it");
  assert.match(templateProblems({ ...good, components: componentsState(data).components }).join(), /SafetyTips isn't installed/);
}));

test("Safety Tips and Crowd Deny differ between sides only when both sides asked for them", () => {
  const core = { CertificateRevocation: { version: "10918", checked: true } };
  const newer = { components: { ...core, SafetyTips: { version: "3121", checked: true }, "Crowd Deny": { version: "2025.11.3.1", checked: true } } };
  const older = { components: { ...core, SafetyTips: { version: null, checked: false }, "Crowd Deny": { version: null, checked: false } } };
  assert.deepEqual(componentsMismatch([newer, older]), []);
  assert.deepEqual(componentsMismatch([newer, { components: { ...newer.components, SafetyTips: { version: "3122", checked: true } } }]), ["component SafetyTips differs (3121 vs 3122)"]);
  assert.deepEqual(componentsMismatch([newer, { components: { ...newer.components, SafetyTips: { version: null, checked: true } } }]), ["component SafetyTips differs (3121 vs none)"]);
  assert.deepEqual(componentsMismatch([newer, { components: { ...older.components, CertificateRevocation: { version: null, checked: false } } }]), ["component CertificateRevocation differs (10918 vs none)"]);
});

test("waiting for components fails at its deadline instead of saving a template without them", withData(async (data) => {
  await assert.rejects(waitForStartupComponents({ dataDir: data, launchedAt: Date.now(), deadlineMs: 50, pollMs: 10 }), /installed every startup component/);
}));

test("a template saved mid-write is refused, a settled one passes", () => {
  assert.deepEqual(templateProblems(good), []);
  const midWrite = { sizes: { uboStoreMB: 66.0, uboBlobsMB: 7.8, uboLogMB: 3.4 }, components: good.components };
  assert.equal(templateProblems(midWrite).length, 3);
  assert.match(templateProblems({ ...good, components: { PKIMetadata: { version: null, checked: true } } })[0], /PKIMetadata isn't installed/);
});

test("two sides whose uBO stores differ by more than a fifth are refused", () => {
  assert.deepEqual(sidesProblems([good, { ...good, sizes: { ...good.sizes, uboStoreMB: 36 } }]), []);
  assert.equal(sidesProblems([good, { ...good, sizes: { ...good.sizes, uboStoreMB: 66 } }]).length, 1);
});

test("uBO's store counts as settled only once its LevelDB log is flushed, and its signature sees blob writes", withData((data) => {
  const store = join(data, "Chromium", "Default", "Local Extension Settings", UBO_ID);
  const blobs = join(data, "Chromium", "Default", "IndexedDB", `chrome-extension_${UBO_ID}_0.indexeddb.blob`, "1", "00");
  mkdirSync(store, { recursive: true });
  mkdirSync(blobs, { recursive: true });
  writeFileSync(join(store, "000012.log"), Buffer.alloc(2 * MB));
  writeFileSync(join(store, "000013.ldb"), Buffer.alloc(MB));
  assert.equal(uboSettled(data), false);
  writeFileSync(join(store, "000012.log"), Buffer.alloc(4096));
  assert.equal(uboSettled(data), true);
  const before = uboSignature(data);
  writeFileSync(join(blobs, "1"), Buffer.alloc(MB));
  assert.notEqual(uboSignature(data), before);
  const sizes = templateSizes(data);
  assert.equal(Math.round(sizes.uboBlobsMB), 1);
  assert.ok(sizes.uboStoreMB > 1 && sizes.uboStoreMB < 1.01);
}));
