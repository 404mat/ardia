import assert from "node:assert/strict";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import net from "node:net";
import { tmpdir } from "node:os";
import { join } from "node:path";
import test from "node:test";

import {
  CHECKS,
  KNOWN_GAPS,
  NOT_SET_UP,
  classify,
  connectControl,
  controlPath,
  failed,
  hostPlatform,
  judgeBlockerSettings,
  judgeCopy,
  judgeExtensionsList,
  judgeExtensionsPage,
  judgeUpdates,
  knownGaps,
  launcherOf,
  markdown,
  parseArgs,
  pollUntil,
  runFeatureChecks,
  seedSession,
  startFixture,
  updatesExpectation,
  windowsPipe,
  wrongPlatformCopy,
} from "./verify-packaged-features.mjs";

const MAC_SYNC_COPY = [
  "iCloud Drive is off on this Mac",
  "Turn on iCloud Drive in System Settings, or pick any folder that syncs, like Dropbox.",
  "Open iCloud Settings",
  "Syncing will stop on this device. Everything on this Mac stays as it is.",
];
const PORTABLE_SYNC_COPY = [
  "Your sync folder is unavailable",
  "Choose a folder that syncs, like one in OneDrive or Dropbox.",
  "Choose Folder…",
  "Syncing will stop on this device. Everything on this PC stays as it is.",
];
const READY_BLOCKER = { loaded: true, ready: true, enabled: true, settingsAvailable: true, lists: 6, enabledLists: 4, networkFilters: 90_000, cosmeticFilters: 40_000, error: null };
const SET_UP = { configured: false, buildConfigured: true, notSetUp: NOT_SET_UP, buildNotSetUp: null, channel: "nightly", canCheck: true, version: "0.3.0" };
const NOT_CONFIGURED = { ...SET_UP, buildConfigured: false, buildNotSetUp: NOT_SET_UP };

test("parseArgs reads the launch and attach forms and refuses what can't run", () => {
  const launched = parseArgs(["--app", "/tmp/Ardia.app", "--platform", "macos", "--out", "/tmp/out"]);
  assert.equal(launched.platform, "macos");
  assert.equal(launched.expectUpdates, "auto");
  assert.equal(launched.timeoutSeconds, 60);
  const attached = parseArgs(["--attach-pipe", "ardia-control-x", "--cdp-port", "9333", "--platform", "windows", "--out", "/tmp/out", "--known", "copy.platform", "--only", "copy.platform,updates.configured", "--enforce-all"]);
  assert.equal(attached.attachPipe, "ardia-control-x");
  assert.equal(attached.cdpPort, 9333);
  assert.deepEqual(attached.known, ["copy.platform"]);
  assert.deepEqual(attached.only, ["copy.platform", "updates.configured"]);
  assert.equal(attached.enforceAll, true);
  assert.equal(parseArgs(["-h"]).help, true);
  assert.throws(() => parseArgs(["--app", "/tmp/a"]), /--out is required/);
  assert.throws(() => parseArgs(["--out", "/tmp/out"]), /--app is required unless attaching/);
  assert.throws(() => parseArgs(["--attach-socket", "/tmp/s", "--out", "/tmp/out"]), /--cdp-port is required/);
  assert.throws(() => parseArgs(["--attach-socket", "/tmp/s", "--attach-pipe", "p", "--cdp-port", "1", "--out", "/tmp/out"]), /at most one/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--platform", "beos"]), /--platform must be one of/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--only", "nope"]), /no check nope/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--cdp-port", "70000"]), /1\.\.65535/);
  assert.throws(() => parseArgs(["--app", "/tmp/a", "--out", "/tmp/o", "--expect-updates", "maybe"]), /auto, configured or off/);
  assert.throws(() => parseArgs(["--app"]), /--app needs a value/);
  assert.throws(() => parseArgs(["--bogus"]), /unknown argument --bogus/);
});

test("hostPlatform maps Node's platform names", () => {
  assert.equal(hostPlatform("darwin"), "macos");
  assert.equal(hostPlatform("win32"), "windows");
  assert.equal(hostPlatform("linux"), "linux");
});

test("every known gap names a real check and an issue", () => {
  const ids = CHECKS.map((check) => check.id);
  for (const [platform, gaps] of Object.entries(KNOWN_GAPS)) {
    for (const [id, issue] of Object.entries(gaps)) {
      assert.ok(ids.includes(id), `${platform} lists unknown check ${id}`);
      assert.match(issue, /^#\d+$/, `${platform} ${id} names no issue`);
    }
  }
  assert.deepEqual(KNOWN_GAPS.macos, {}, "macOS ships every feature, so it enforces every check");
});

test("Settings copy naming the Mac fails on Windows and Linux but not on macOS", () => {
  assert.deepEqual(wrongPlatformCopy(MAC_SYNC_COPY, "macos"), []);
  const hits = wrongPlatformCopy(MAC_SYNC_COPY, "windows");
  assert.deepEqual([...new Set(hits.map((hit) => hit.needle))].sort(), ["Open iCloud Settings", "iCloud Drive", "this Mac"]);
  assert.equal(judgeCopy(MAC_SYNC_COPY, "linux").ok, false);
  assert.match(judgeCopy(MAC_SYNC_COPY, "windows").detail, /"iCloud Drive", "this Mac", "Open iCloud Settings"|"iCloud Drive"/);
  assert.equal(judgeCopy(MAC_SYNC_COPY, "macos").ok, true);
  assert.equal(judgeCopy(PORTABLE_SYNC_COPY, "windows").ok, true);
  assert.equal(judgeCopy(["Everything on THIS MAC stays"], "linux").ok, false, "matching ignores case");
  assert.equal(judgeCopy([], "windows").ok, false, "no copy is a failure, never a pass");
});

test("updates are expected where the build ships update config", () => {
  assert.equal(updatesExpectation({ platform: "macos" }).expect, "configured");
  assert.equal(updatesExpectation({ platform: "linux" }).expect, "configured");
  const installed = updatesExpectation({ platform: "windows", app: "C:/Users/a/AppData/Local/Programs/Ardia", exists: (path) => path.endsWith("unins000.exe") });
  assert.equal(installed.expect, "configured");
  const fromExe = updatesExpectation({ platform: "windows", app: "C:/Ardia/Ardia.exe", exists: (path) => path.replace(/\\/g, "/") === "C:/Ardia/unins000.exe" });
  assert.equal(fromExe.expect, "configured");
  const portable = updatesExpectation({ platform: "windows", app: "C:/temp/ArdiaGPUI", exists: () => false });
  assert.equal(portable.expect, "off");
  assert.equal(updatesExpectation({ platform: "windows", expect: "configured" }).expect, "configured");
});

test("judgeUpdates fails a build that would say updates aren't set up", () => {
  const configured = { expect: "configured", why: "test" };
  assert.equal(judgeUpdates(SET_UP, configured).ok, true, "a scratch instance isn't set up, but the build is");
  const missing = judgeUpdates(NOT_CONFIGURED, configured);
  assert.equal(missing.ok, false);
  assert.match(missing.detail, /Updates aren't set up for this build/);
  assert.equal(judgeUpdates(NOT_CONFIGURED, { expect: "off", why: "portable" }).ok, true);
  assert.equal(judgeUpdates(SET_UP, { expect: "off", why: "portable" }).ok, false);
  assert.equal(judgeUpdates(SET_UP, configured, "0.3.0").ok, true);
  assert.match(judgeUpdates(SET_UP, configured, "0.4.0").detail, /expected 0\.4\.0/);
  assert.match(judgeUpdates({ ...SET_UP, version: "" }, configured).detail, /no version/);
  assert.match(judgeUpdates({ ...SET_UP, channel: "beta" }, configured).detail, /channel "beta"/);
  assert.equal(judgeUpdates(undefined, configured).ok, false);
});

test("judgeBlockerSettings fails whenever Settings would grey out Content Blocking", () => {
  assert.equal(judgeBlockerSettings(READY_BLOCKER).ok, true);
  for (const broken of [
    { loaded: false },
    { ready: false },
    { enabled: false },
    { settingsAvailable: false },
    { enabledLists: 0 },
    { error: "uBlock Origin didn't answer" },
  ]) {
    const verdict = judgeBlockerSettings({ ...READY_BLOCKER, ...broken });
    assert.equal(verdict.ok, false, JSON.stringify(broken));
    assert.match(verdict.detail, /greyed out or off/);
  }
  assert.equal(judgeBlockerSettings(null).ok, false);
});

test("the extensions checks need a list and a rendered extensions manager", () => {
  assert.equal(judgeExtensionsList([{ id: "a", name: "Dark Reader", enabled: true }]).ok, true);
  assert.match(judgeExtensionsList([]).detail, /no user extensions/);
  assert.equal(judgeExtensionsList({ error: "x" }).ok, false);
  const rendered = { url: "chrome://extensions/", title: "Extensions", readyState: "complete", manager: true, items: 0, textLength: 120, errorPage: false };
  assert.equal(judgeExtensionsPage(rendered).ok, true);
  assert.equal(judgeExtensionsPage({ ...rendered, manager: false }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, textLength: 0 }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, url: "chrome-error://chromewebdata/", errorPage: true }).ok, false);
  assert.equal(judgeExtensionsPage({ ...rendered, url: "about:blank" }).ok, false);
  assert.equal(judgeExtensionsPage(null).ok, false);
});

test("known gaps turn a failure into XFAIL and a pass into an XPASS that fails the run", () => {
  const results = [
    { id: "copy.platform", status: "FAIL", detail: "iCloud" },
    { id: "extensions.page", status: "PASS", detail: "rendered" },
    { id: "adblock.blocks", status: "FAIL", detail: "not blocked" },
    { id: "updates.configured", status: "SKIP", detail: "skipped" },
  ];
  const classified = classify(results, { "copy.platform": "#7450", "extensions.page": "#7451" });
  assert.deepEqual(classified.map((result) => result.status), ["XFAIL", "XPASS", "FAIL", "SKIP"]);
  assert.match(classified[1].detail, /take extensions.page out of KNOWN_GAPS \(#7451\)/);
  assert.deepEqual(failed(classified).map((result) => result.id), ["extensions.page", "adblock.blocks"]);
  assert.deepEqual(knownGaps("windows", { enforceAll: true }), {});
  assert.deepEqual(knownGaps("macos", { extra: ["extensions.page"] }), { "extensions.page": "--known" });
  assert.equal(knownGaps("windows")["copy.platform"], "#7450");
});

test("markdown lists every check and says what is enforced", () => {
  const text = markdown({
    platform: "windows",
    ok: true,
    elapsedMs: 4200,
    knownGaps: { "copy.platform": "#7450" },
    results: [
      { id: "adblock.blocks", status: "PASS", detail: "blocked | ERR_BLOCKED_BY_CLIENT" },
      { id: "copy.platform", status: "XFAIL", issue: "#7450", detail: "iCloud" },
    ],
  });
  assert.match(text, /### Packaged features \(windows\)/);
  assert.match(text, /\| adblock.blocks \| PASS \| blocked \\\| ERR_BLOCKED_BY_CLIENT \|/);
  assert.match(text, /\| copy.platform \| XFAIL \(#7450\) \| iCloud \|/);
  assert.match(text, /Enforced on windows: adblock.blocks\. Known gaps: copy.platform \(#7450\)\./);
  assert.match(text, /All enforced checks passed in 4\.2 s/);
});

test("launcherOf finds the packaged launcher on each platform", () => {
  const files = new Set(["/opt/ardia/bin/ardia", "C:/Ardia/Ardia.exe", "/squash/AppRun"]);
  const exists = (path) => files.has(path.replace(/\\/g, "/"));
  const isFile = () => false;
  assert.equal(launcherOf("/opt/ardia", "linux", exists, isFile).replace(/\\/g, "/"), "/opt/ardia/bin/ardia");
  assert.equal(launcherOf("/squash", "linux", exists, isFile).replace(/\\/g, "/"), "/squash/AppRun");
  assert.equal(launcherOf("C:/Ardia", "windows", exists, isFile).replace(/\\/g, "/"), "C:/Ardia/Ardia.exe");
  assert.equal(launcherOf("/Applications/Ardia.app", "macos", exists, isFile), "/Applications/Ardia.app");
  assert.equal(launcherOf("/usr/bin/ardia", "linux", () => true, () => true), "/usr/bin/ardia");
  assert.throws(() => launcherOf("/nowhere", "linux", exists, isFile), /has none of bin\/ardia/);
});

test("windowsPipe matches the control pipe named by ardia.pipes", () => {
  const dir = mkdtempSync(join(tmpdir(), "features-pipes-"));
  try {
    assert.equal(windowsPipe(dir, []), null);
    const slot = "0123456789abcdef0123456789ABCDEF";
    writeFileSync(join(dir, "ardia.pipes"), `\r\n${slot}\r\n`);
    const names = ["other-pipe", `ardia-control-S-1-5-21-1-${slot.toLowerCase()}`, "ardia-control-S-1-5-21-1-ffffffffffffffffffffffffffffffff"];
    assert.equal(windowsPipe(dir, names), names[1]);
    assert.equal(windowsPipe(dir, ["ardia-control-x-ffff"]), null);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
  assert.equal(controlPath({ attachPipe: "ardia-control-x" }), "\\\\.\\pipe\\ardia-control-x");
  assert.equal(controlPath({ attachPipe: "\\\\.\\pipe\\p" }), "\\\\.\\pipe\\p");
  assert.equal(controlPath({ attachSocket: "/tmp/ArdiaControl.sock" }), "/tmp/ArdiaControl.sock");
});

test("seedSession turns control on and onboarding off for the scratch profile", () => {
  const dir = mkdtempSync(join(tmpdir(), "features-seed-"));
  try {
    seedSession(dir);
    const session = JSON.parse(readFileSync(join(dir, "session.json"), "utf8"));
    assert.equal(session.settings.cliControl, true);
    assert.equal(session.settings.onboardingCompleted, true);
    assert.deepEqual(session.windowOrder, ["features-w1"]);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("pollUntil returns the settled value or the last one at the deadline", async () => {
  let reads = 0;
  const settled = await pollUntil(async () => ++reads, { timeoutMs: 2000, everyMs: 5, settled: (value) => value >= 3 });
  assert.deepEqual(settled, { value: 3, settled: true });
  const timedOut = await pollUntil(async () => {
    throw new Error("not yet");
  }, { timeoutMs: 30, everyMs: 10 });
  assert.equal(timedOut.settled, false);
  assert.match(timedOut.error.message, /not yet/);
});

test("the fixture serves a page and counts first-party requests", async () => {
  const fixture = await startFixture();
  try {
    const page = await (await fetch(fixture.url)).text();
    assert.match(page, /<title>Ardia Feature Fixture<\/title>/);
    const own = await (await fetch(new URL("/first-party.json", fixture.url))).json();
    assert.deepEqual(own, { ok: true });
    assert.equal(fixture.firstPartyHits(), 1);
  } finally {
    await fixture.close();
  }
});

function socketPath(dir) {
  return process.platform === "win32" ? `\\\\.\\pipe\\features-test-${process.pid}-${Date.now()}` : join(dir, "ArdiaControl.sock");
}

async function fakeArdia(answers) {
  const dir = mkdtempSync(join(tmpdir(), "features-control-"));
  const path = socketPath(dir);
  const calls = [];
  const server = net.createServer((socket) => {
    let buffer = "";
    socket.setEncoding("utf8");
    socket.on("data", (chunk) => {
      buffer += chunk;
      let at;
      while ((at = buffer.indexOf("\n")) >= 0) {
        const request = JSON.parse(buffer.slice(0, at));
        buffer = buffer.slice(at + 1);
        calls.push(request.method);
        const answer = answers[request.method];
        const reply = answer === undefined
          ? { id: request.id, error: { code: "unknown_method", message: request.method } }
          : { id: request.id, result: typeof answer === "function" ? answer(request.params) : answer };
        socket.write(`${JSON.stringify(reply)}\n`);
      }
    });
  });
  await new Promise((done) => server.listen(path, done));
  return {
    path,
    calls,
    close: async () => {
      await new Promise((done) => server.close(done));
      rmSync(dir, { recursive: true, force: true });
    },
  };
}

test("connectControl answers results and turns error replies into errors", async () => {
  const ardia = await fakeArdia({ hello: { app: "Ardia", protocol: 4 } });
  const control = await connectControl(ardia.path);
  try {
    assert.deepEqual(await control.call("hello", { protocol: 4 }), { app: "Ardia", protocol: 4 });
    await assert.rejects(control.call("nope"), /nope: unknown_method/);
  } finally {
    control.close();
    await ardia.close();
  }
});

test("runFeatureChecks writes a report from features.status and extensions.list", async () => {
  const status = {
    platform: "windows",
    updates: NOT_CONFIGURED,
    adBlocker: READY_BLOCKER,
    syncCopy: MAC_SYNC_COPY,
  };
  const ardia = await fakeArdia({ "features.status": status, "extensions.list": [] });
  const control = await connectControl(ardia.path);
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({
      control,
      cdpPort: 1,
      platform: "windows",
      out,
      app: join(out, "ArdiaGPUI"),
      only: ["adblock.settings", "updates.configured", "copy.platform", "extensions.listed"],
      timeoutSeconds: 2,
    });
    assert.deepEqual(
      report.results.map((result) => [result.id, result.status]),
      [
        ["adblock.settings", "PASS"],
        ["updates.configured", "PASS"],
        ["copy.platform", "XFAIL"],
        ["extensions.listed", "PASS"],
      ],
    );
    assert.equal(report.ok, true);
    const written = JSON.parse(readFileSync(join(out, "features.json"), "utf8"));
    assert.equal(written.results.length, 4);
    assert.match(readFileSync(join(out, "features.md"), "utf8"), /copy.platform \| XFAIL \(#7450\)/);
    assert.deepEqual(JSON.parse(readFileSync(join(out, "features-status.json"), "utf8")), status);

    const enforced = await runFeatureChecks({ control, cdpPort: 1, platform: "windows", out, only: ["copy.platform"], enforceAll: true, timeoutSeconds: 1 });
    assert.equal(enforced.ok, false);
    assert.equal(enforced.results[0].status, "FAIL");

    mkdirSync(join(out, "installed"), { recursive: true });
    writeFileSync(join(out, "installed", "unins000.exe"), "");
    const installed = await runFeatureChecks({ control, cdpPort: 1, platform: "windows", out, app: join(out, "installed"), only: ["updates.configured"], timeoutSeconds: 1 });
    assert.equal(installed.results[0].status, "FAIL", "an installed copy without update config fails");
    assert.match(installed.results[0].detail, /Updates aren't set up for this build/);
  } finally {
    control.close();
    await ardia.close();
    rmSync(out, { recursive: true, force: true });
  }
});

test("runFeatureChecks reports a status it never got as a failure, not a pass", async () => {
  const ardia = await fakeArdia({});
  const control = await connectControl(ardia.path);
  const out = mkdtempSync(join(tmpdir(), "features-out-"));
  try {
    const report = await runFeatureChecks({ control, cdpPort: 1, platform: "macos", out, only: ["adblock.settings", "updates.configured"], timeoutSeconds: 1 });
    assert.deepEqual(report.results.map((result) => result.status), ["FAIL", "FAIL"]);
    assert.match(report.results[0].detail, /features.status didn't answer: .*unknown_method/);
    assert.equal(report.ok, false);
  } finally {
    control.close();
    await ardia.close();
    rmSync(out, { recursive: true, force: true });
  }
});
