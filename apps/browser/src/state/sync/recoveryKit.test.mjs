import assert from "node:assert/strict";
import { test } from "node:test";

const answers = [];
globalThis.acTestNativeModules = { ArdiaSync: { qrCode: () => answers.shift()() } };

const { recoveryQrCode, takeSyncCodeCounts } = await import("./recoveryKit.ts");

test("a shown code counts once, and a declined or failed request counts as declined and shows nothing", async () => {
  answers.push(async () => "data:image/png;base64,AAAA", async () => null, async () => Promise.reject(new Error("locked")));
  assert.equal(await recoveryQrCode(1), "data:image/png;base64,AAAA");
  assert.equal(await recoveryQrCode(1), null);
  assert.equal(await recoveryQrCode(1), null);
  assert.deepEqual(takeSyncCodeCounts(), { sync_codes_shown: 1, sync_codes_declined: 2 });
  assert.deepEqual(takeSyncCodeCounts(), { sync_codes_shown: 0, sync_codes_declined: 0 }, "taking the counts starts them again at zero");
});

const { recoveryDisclosure, recoverySession, STALE_RECOVERY_ANSWER } = await import("./recoveryKit.ts");

function fakeIo() {
  const io = { revokes: 0, listeners: new Set(), removed: 0, epoch: 7 };
  io.session = () => io.epoch;
  io.revoke = () => void (io.revokes++, io.epoch++);
  io.onRevoked = (listener) => {
    io.listeners.add(listener);
    return { remove: () => void (io.listeners.delete(listener), io.removed++) };
  };
  io.fire = (reason) => {
    io.epoch++;
    [...io.listeners].forEach((listener) => listener(reason));
  };
  return io;
}

const deferred = () => {
  let resolve;
  const promise = new Promise((done) => (resolve = done));
  return { promise, resolve };
};

test("each request carries the session it was asked in, so a native call queued before a close is refused before it prompts", async () => {
  const io = fakeIo();
  const disclosure = recoveryDisclosure(() => {}, io);
  const asked = [];
  const words = deferred();
  const shown = disclosure.guard((session) => (asked.push(session), words.promise));
  assert.deepEqual(asked, [7]);
  disclosure.close();
  assert.equal(io.epoch, 8, "closing moves the native session on, so the queued call's session 7 is stale");
  words.resolve(["abandon", "art"]);
  assert.equal(await shown, STALE_RECOVERY_ANSWER);
  assert.equal(await disclosure.guard(() => (asked.push("late"), "late")), STALE_RECOVERY_ANSWER, "nothing new starts once closed");
  assert.deepEqual(asked, [7]);
});

test("a recovery secret that arrives after the sheet closed is dropped as stale, and closing revokes the native grant once", async () => {
  const io = fakeIo();
  const disclosure = recoveryDisclosure(() => {}, io);
  const words = deferred();
  const shown = disclosure.guard(() => words.promise);
  disclosure.close();
  disclosure.close();
  words.resolve(["abandon", "art"]);
  assert.equal(await shown, STALE_RECOVERY_ANSWER);
  assert.equal(io.revokes, 1);
  assert.equal(io.removed, 1);
  assert.equal(disclosure.open, false);
});

test("locking or sleeping clears what is shown and drops a secret still on its way as stale", async () => {
  for (const reason of ["locked", "slept", "keyChanged"]) {
    const io = fakeIo();
    const cleared = [];
    const disclosure = recoveryDisclosure((why) => cleared.push(why), io);
    const qr = deferred();
    const shown = disclosure.guard(() => qr.promise);
    io.fire(reason);
    qr.resolve("data:image/png;base64,AAAA");
    assert.equal(await shown, STALE_RECOVERY_ANSWER, `${reason} drops a code that was on its way`);
    assert.deepEqual(cleared, [reason]);
    assert.equal(disclosure.open, true, `${reason} keeps the sheet open for a fresh, authenticated request`);
    const sessions = [];
    assert.equal(await disclosure.guard((session) => (sessions.push(session), "fresh")), "fresh");
    assert.deepEqual(sessions, [8], "a fresh request carries the session after the revocation");
    assert.equal(io.revokes, 0, "a native revocation isn't echoed back");
    disclosure.close();
    io.fire(reason);
    assert.deepEqual(cleared, [reason], "a closed sheet hears no more revocations");
  }
});

test("a failed, missing or declined native answer is a fresh null, never the stale marker", async () => {
  const disclosure = recoveryDisclosure(() => {}, fakeIo());
  assert.equal(await disclosure.guard(() => Promise.reject(new Error("format"))), null);
  assert.equal(await disclosure.guard(() => undefined), null);
  assert.equal(await disclosure.guard(() => { throw new Error("sync"); }), null);
  assert.equal(await disclosure.guard(() => Promise.resolve(null)), null);
  assert.equal(await disclosure.guard(() => Promise.resolve("/tmp/kit.pdf")), "/tmp/kit.pdf");
});

test("the native module's session, revocation event and revoke call reach the session", async () => {
  const listeners = [];
  let revokes = 0;
  const native = globalThis.acTestNativeModules.ArdiaSync;
  native.addListener = (name, listener) => {
    listeners.push({ name, listener });
    return { remove() {} };
  };
  native.revokeRecoveryGrant = () => void revokes++;
  native.recoveryDisclosureSession = () => 41;
  const cleared = [];
  const disclosure = recoveryDisclosure((why) => cleared.push(why));
  assert.deepEqual(listeners.map((l) => l.name), ["onRecoveryRevoked"]);
  assert.equal(recoverySession(), 41);
  assert.equal(await disclosure.guard((session) => session), 41);
  listeners[0].listener({ reason: "slept" });
  assert.deepEqual(cleared, ["slept"]);
  disclosure.close();
  assert.equal(revokes, 1);
  native.recoveryDisclosureSession = () => {
    throw new Error("gone");
  };
  assert.equal(recoverySession(), 0, "a native failure falls back to a session the native side refuses");
});

test("every recovery secret the sync sheets ask for goes through the sheet's disclosure session, and stale answers never overwrite newer state", async () => {
  const { readFileSync } = await import("node:fs");
  const sheets = readFileSync(new URL("../../components/settings/panes/SyncSheets.tsx", import.meta.url), "utf8");
  for (const call of ["recoveryQrCode", "recoveryWords", "copyRecoveryKit", "shareRecoveryKit", "copyRecoveryPhrase"]) {
    assert.ok(sheets.includes(`disclosed(${call})`), `${call} goes through disclosed`);
    assert.ok(!new RegExp(`(?<!disclosed\\()\\b${call}\\(`).test(sheets), `${call} is never called outside disclosed`);
  }
  assert.ok(sheets.includes("disclosed((session) => saveRecoveryKit(format, session))"));
  assert.equal(sheets.match(/useRecoveryDisclosure\(/g)?.length, 2, "both sheets that disclose open a session");
  assert.ok(sheets.includes("code !== STALE_RECOVERY_ANSWER && setQr(code)"));
  assert.ok(sheets.includes("phrase !== STALE_RECOVERY_ANSWER && asked === wordsAsked.current"));
  assert.ok(sheets.includes("const hideWords = () => void (wordsAsked.current++, setWords(null));"), "hiding the words invalidates a Show Words still on its way");
  const section = readFileSync(new URL("../../components/settings/panes/SyncSection.tsx", import.meta.url), "utf8");
  assert.ok(section.includes("copyRecoveryPhrase(recoverySession())"), "the menu's Copy Recovery Code carries the session it was chosen in");
});
