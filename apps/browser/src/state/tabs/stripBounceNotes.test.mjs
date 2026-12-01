import assert from "node:assert/strict";
import { after, test } from "node:test";

globalThis.__DEV__ = false;

class FakeStrip {
  rev = 0;
  tabs = [];
  active = 0;
  appWindow = undefined;
  commands = [];
  outbox = [];
  listen(listener) {
    this.listener = listener;
    return { remove() {} };
  }
  snapshot() {
    return Promise.resolve({ rev: this.rev, cmd: null, strips: this.tabs.length ? [this.state()] : [] });
  }
  command(command, id) {
    this.commands.push({ id, command });
  }
  state() {
    return {
      strip: 7,
      window: 70,
      ...(this.appWindow ? { appWindow: this.appWindow } : {}),
      profile: "",
      tabs: this.tabs.map((t, index) => ({ key: t.key, browser: t.browser, index, active: t.browser === this.active, pinned: false, group: null })),
      groups: [],
    };
  }
  emit(cmd, extra = {}) {
    const consent = typeof cmd === "number" && cmd >= 0 ? client.consentToken() : null;
    this.outbox.push({ rev: ++this.rev, cmd, strips: [this.state()], ...(consent ? { consent } : {}), ...extra });
  }
  select(key) {
    this.active = this.tabs.find((t) => t.key === key).browser;
  }
  runOne() {
    const next = this.commands.shift();
    if (!next) return null;
    if (next.command.op === "activate") this.select(next.command.key);
    this.emit(next.id);
    return next.id;
  }
  deliver() {
    const out = this.outbox;
    this.outbox = [];
    for (const tx of out) this.listener(tx);
    return out.length;
  }
}

const chrome = new FakeStrip();
globalThis.acTestTabStrip = chrome;
const stub = await import("../../test-native/index.ts");
globalThis.fetch = async () => ({ status: 503 });
const client = await import("../telemetry/client.ts");
const { useBrowser } = await import("../browser/store.ts");
const { startChromeTabs } = await import("./chromeTabs.ts");
const { takeStripBounceCounts } = await import("./stripBounce.ts");
const { useMedia } = await import("../media/media.ts");

const S = () => useBrowser.getState();
const tick = () => new Promise((r) => setImmediate(r));
const shownIn = (w) => S().windows[w].activeTabIds[S().windows[w].profileId];

const realNow = Date.now;
let skew = 0;
Date.now = () => realNow() + skew;

client.loadChoice();
client.setSharing(true, "onboarding");
startChromeTabs();
S().hydrate({});
const w = S().createWindow({ url: "a.com" });
const b = S().newTab(w, { url: "b.com", background: true });
const [a] = S().windows[w].tabIds;
chrome.appWindow = w;
chrome.tabs = S().windows[w].tabIds.map((key, i) => ({ key, browser: i + 1 }));
chrome.active = 1;
chrome.emit(-1, { trigger: "insert" });

async function settle() {
  for (let i = 0; i < 50; i++) {
    await tick();
    const delivered = chrome.deliver();
    await tick();
    const ran = chrome.runOne() !== null;
    if (!delivered && !ran && !chrome.outbox.length && !chrome.commands.length) return;
  }
  throw new Error("never settled");
}

async function switchAndAck(to) {
  S().activate(to);
  await tick();
  const ack = chrome.runOne();
  assert.ok(ack !== null, "the switch was sent to Chromium");
  chrome.deliver();
  return ack;
}

const bounceLogs = async () => {
  await client.saveQueueNow();
  const saved = JSON.parse(stub.docs.get("telemetry-queue.json") ?? '{"logs":[]}');
  return (saved.logs ?? []).filter((l) => /had just left/.test(JSON.stringify(l)));
};

await settle();
takeStripBounceCounts();
after(() => client.setSharing(false, "settings"));

async function showing(key) {
  if (shownIn(w) !== key) {
    S().activate(key);
    await settle();
  }
  takeStripBounceCounts();
}

const browserOf = (key) => chrome.tabs.find((t) => t.key === key).browser;

test("a late deferred activation that names the tab just left is logged with its trigger, the deferral and where it came from", async () => {
  await showing(a);
  assert.equal(shownIn(w), a);
  await switchAndAck(b);
  assert.equal(shownIn(w), b);
  chrome.select(a);
  chrome.emit(null, { trigger: "activate", deferred: true, deferredInferred: true, deferredCmd: 12 });
  chrome.deliver();
  const counts = takeStripBounceCounts();
  assert.equal(counts.strip_bounces_back, 1);
  assert.equal(counts.strip_bounces_back_activate, 1);
  assert.equal(counts.strip_bounces_back_deferred, 1);
  assert.equal(counts.strip_bounces_back_active_fallback, 0);
  assert.equal(counts.strip_bounces_back_unknown, 0);
  const logs = await bounceLogs();
  const log = JSON.stringify(logs.at(-1));
  for (const field of [/"trigger"[^}]*"activate"/, /"deferred"[^}]*true/, /"deferredInferred"[^}]*true/, /"deferredFor"[^}]*"older"/, /"inflight"[^}]*"none"/, /"siblings"[^}]*false/, /"pendingActive"[^}]*false/])
    assert.match(log, field);
  assert.match(log, /"sinceAckMs","value":\{"intValue":"\d+"/);
  assert.doesNotMatch(log, new RegExp(`${a}|${b}|a\\.com|b\\.com`), "no tab keys or addresses");
  await settle();
});

test("a deferral asked for by the switch Chromium just answered reads as lastAck, and a first-tab stand-in as activeFallback", async () => {
  await showing(a);
  const ack = await switchAndAck(b);
  chrome.select(a);
  chrome.emit(null, { trigger: "attach", activeFallback: true, deferredCmd: ack });
  chrome.deliver();
  const counts = takeStripBounceCounts();
  assert.equal(counts.strip_bounces_back_attach, 1);
  assert.equal(counts.strip_bounces_back_active_fallback, 1);
  assert.equal(counts.strip_bounces_back_deferred, 0);
  const log = JSON.stringify((await bounceLogs()).at(-1));
  assert.match(log, /"deferredFor"[^}]*"lastAck"/);
  assert.match(log, /"activeFallback"[^}]*true/);
  await settle();
});

test("a report from an older native build without a trigger still counts, as unknown", async () => {
  await showing(a);
  await switchAndAck(b);
  chrome.select(a);
  chrome.emit(null);
  chrome.deliver();
  const counts = takeStripBounceCounts();
  assert.equal(counts.strip_bounces_back, 1);
  assert.equal(counts.strip_bounces_back_unknown, 1);
  assert.match(JSON.stringify((await bounceLogs()).at(-1)), /"trigger"[^}]*"unknown"/);
  await settle();
});

async function postponedSwitchAcrossOptIn(optInBeforeDelivery) {
  const from = shownIn(w);
  const to = from === a ? b : a;
  await client.setSharing(false, "settings");
  S().activate(to);
  await tick();
  const asked = chrome.commands.shift();
  assert.equal(asked.command.key, to);
  chrome.emit(asked.id, { deferred: true });
  if (optInBeforeDelivery) await client.setSharing(true, "settings");
  chrome.deliver();
  await tick();
  assert.equal(chrome.commands.length, 0, "the postponed switch is not sent again");
  if (!optInBeforeDelivery) await client.setSharing(true, "settings");
  takeStripBounceCounts();
  S().activate(from);
  await tick();
  assert.equal(chrome.commands.length, 0, "Chromium already shows the tab, so nothing is sent");
  chrome.select(to);
  chrome.emit(null, { trigger: "activate", deferred: true, deferredCmd: asked.id });
  chrome.deliver();
  assert.equal(takeStripBounceCounts().strip_bounces_back, 1);
  const log = JSON.stringify((await bounceLogs()).at(-1));
  assert.match(log, /"sinceAckMs","value":\{"intValue":"-1"/);
  assert.doesNotMatch(log, /"deferredFor"[^}]*"lastAck"/);
  assert.match(log, /"deferredFor"[^}]*"older"/);
  await settle();
}

test("an answer Chromium gave while sharing was off never reaches a warning sent after sharing is turned on", () => postponedSwitchAcrossOptIn(false));

test("an answer Chromium sent while sharing was off but that arrived after sharing was turned on is not used either", () => postponedSwitchAcrossOptIn(true));

test("a late report that names the tab just left does not undo the switch: the sidebar stays on the new tab and Chromium is asked for it again", async () => {
  await showing(a);
  await switchAndAck(b);
  assert.equal(shownIn(w), b);
  chrome.select(a);
  chrome.emit(null, { trigger: "insert" });
  chrome.deliver();
  await tick();
  assert.equal(shownIn(w), b, "the sidebar keeps the tab the person clicked");
  assert.deepEqual(
    chrome.commands.map((c) => [c.command.op, c.command.key]),
    [["activate", b]],
    "Chromium is asked for the tab the person clicked again",
  );
  await settle();
  assert.equal(chrome.active, browserOf(b), "Chromium ends on the tab the person clicked");
  assert.equal(shownIn(w), b);
  const counts = takeStripBounceCounts();
  assert.equal(counts.strip_bounces_back, 1, "the stale report is still counted");
  assert.equal(counts.strip_bounces_back_held, 1, "and counted as held");
  assert.equal(counts.strip_bounces_back_insert, 1);
  const log = JSON.stringify((await bounceLogs()).at(-1));
  assert.match(log, /"held"[^}]*true/);
  assert.match(log, /"trigger"[^}]*"insert"/);
});

test("the hold needs no telemetry consent: with sharing off the sidebar still stays on the new tab", async () => {
  await showing(a);
  await client.setSharing(false, "settings");
  try {
    await switchAndAck(b);
    chrome.select(a);
    chrome.emit(null, { trigger: "observer" });
    chrome.deliver();
    await tick();
    assert.equal(shownIn(w), b);
    await settle();
    assert.equal(chrome.active, browserOf(b));
  } finally {
    await client.setSharing(true, "settings");
  }
  assert.equal(takeStripBounceCounts().strip_bounces_back_held, 0, "nothing is counted without consent");
});

test("a report that names the tab just left, two seconds after the switch, is Chromium's own choice and is followed", async () => {
  await showing(a);
  await switchAndAck(b);
  skew += 2500;
  chrome.select(a);
  chrome.emit(null, { trigger: "observer" });
  chrome.deliver();
  await tick();
  assert.equal(shownIn(w), a);
  const counts = takeStripBounceCounts();
  assert.equal(counts.strip_bounces_back, 0, "past the judged window it is no bounce");
  assert.equal(counts.strip_bounces_back_held, 0);
  await settle();
});

test("asking Chromium again does not start a new hold: the window runs from the person's click", async () => {
  await showing(a);
  await switchAndAck(b);
  skew += 1500;
  chrome.select(a);
  chrome.emit(null, { trigger: "insert" });
  chrome.deliver();
  await tick();
  assert.equal(shownIn(w), b);
  await settle();
  assert.equal(chrome.active, browserOf(b));
  skew += 1000;
  chrome.select(a);
  chrome.emit(null, { trigger: "insert" });
  chrome.deliver();
  await tick();
  assert.equal(shownIn(w), a, "2.5 s after the click Chromium's report is followed, however often it was asked");
  await settle();
});

test("a tab Chromium shows that the person neither left nor chose is followed", async () => {
  await showing(a);
  const c = S().newTab(w, { url: "c.com", background: true });
  chrome.tabs = S().windows[w].tabIds.map((key, i) => ({ key, browser: i + 1 }));
  chrome.emit(-1, { trigger: "insert" });
  chrome.deliver();
  await settle();
  await switchAndAck(b);
  chrome.select(c);
  chrome.emit(null, { trigger: "activate" });
  chrome.deliver();
  await tick();
  assert.equal(shownIn(w), c, "an extension's pick of another tab reaches the sidebar");
  assert.equal(takeStripBounceCounts().strip_bounces_elsewhere, 1);
  await settle();
});

test("the tab Back to Tab returns to is followed, not held", async () => {
  await showing(a);
  useMedia.setState({ pipOpen: { [a]: "video" } });
  try {
    await switchAndAck(b);
    chrome.select(a);
    chrome.emit(null, { trigger: "activate" });
    chrome.deliver();
    await tick();
    assert.equal(shownIn(w), a, "the picture-in-picture source tab is shown again");
    const counts = takeStripBounceCounts();
    assert.equal(counts.strip_bounces_back_pip, 1);
    assert.equal(counts.strip_bounces_back_held, 0);
    await settle();
  } finally {
    useMedia.setState({ pipOpen: {} });
  }
});
