import assert from "node:assert/strict";
import { test } from "node:test";

const answers = [];
globalThis.acTestNativeModules = { ArdiaSync: { qrCode: () => answers.shift()() } };

const { recoveryQrCode, takeSyncCodeCounts } = await import("./recoveryKit.ts");

test("a shown code counts once, and a declined or failed request counts as declined and shows nothing", async () => {
  answers.push(async () => "data:image/png;base64,AAAA", async () => null, async () => Promise.reject(new Error("locked")));
  assert.equal(await recoveryQrCode(), "data:image/png;base64,AAAA");
  assert.equal(await recoveryQrCode(), null);
  assert.equal(await recoveryQrCode(), null);
  assert.deepEqual(takeSyncCodeCounts(), { sync_codes_shown: 1, sync_codes_declined: 2 });
  assert.deepEqual(takeSyncCodeCounts(), { sync_codes_shown: 0, sync_codes_declined: 0 }, "taking the counts starts them again at zero");
});

const { recoveryDisclosure } = await import("./recoveryKit.ts");

function fakeIo() {
  const io = { revokes: 0, listeners: new Set(), removed: 0 };
  io.revoke = () => void io.revokes++;
  io.onRevoked = (listener) => {
    io.listeners.add(listener);
    return { remove: () => void (io.listeners.delete(listener), io.removed++) };
  };
  io.fire = (reason) => [...io.listeners].forEach((listener) => listener(reason));
  return io;
}

const deferred = () => {
  let resolve;
  const promise = new Promise((done) => (resolve = done));
  return { promise, resolve };
};

test("a recovery secret that arrives after the sheet closed is dropped, and closing revokes the native grant once", async () => {
  const io = fakeIo();
  const disclosure = recoveryDisclosure(() => {}, io);
  const words = deferred();
  const shown = disclosure.guard(words.promise);
  disclosure.close();
  disclosure.close();
  words.resolve(["abandon", "art"]);
  assert.equal(await shown, null);
  assert.equal(io.revokes, 1);
  assert.equal(io.removed, 1);
  assert.equal(disclosure.open, false);
  assert.equal(await disclosure.guard(Promise.resolve("late")), null, "nothing new is shown once closed");
});

test("locking or sleeping clears what is shown and drops a secret still on its way", async () => {
  for (const reason of ["locked", "slept", "keyChanged"]) {
    const io = fakeIo();
    const cleared = [];
    const disclosure = recoveryDisclosure((why) => cleared.push(why), io);
    const qr = deferred();
    const shown = disclosure.guard(qr.promise);
    io.fire(reason);
    qr.resolve("data:image/png;base64,AAAA");
    assert.equal(await shown, null, `${reason} drops a code that was on its way`);
    assert.deepEqual(cleared, [reason]);
    assert.equal(disclosure.open, true, `${reason} keeps the sheet open for a fresh, authenticated request`);
    assert.equal(await disclosure.guard(Promise.resolve("fresh")), "fresh");
    assert.equal(io.revokes, 0, "a native revocation isn't echoed back");
    disclosure.close();
    io.fire(reason);
    assert.deepEqual(cleared, [reason], "a closed sheet hears no more revocations");
  }
});

test("a failed or missing native answer shows nothing", async () => {
  const disclosure = recoveryDisclosure(() => {}, fakeIo());
  assert.equal(await disclosure.guard(Promise.reject(new Error("format"))), null);
  assert.equal(await disclosure.guard(undefined), null);
  assert.equal(await disclosure.guard(Promise.resolve(null)), null);
  assert.equal(await disclosure.guard(Promise.resolve("/tmp/kit.pdf")), "/tmp/kit.pdf");
});

test("the native module's revocation event and revoke call reach the session", async () => {
  const listeners = [];
  let revokes = 0;
  globalThis.acTestNativeModules.ArdiaSync.addListener = (name, listener) => {
    listeners.push({ name, listener });
    return { remove() {} };
  };
  globalThis.acTestNativeModules.ArdiaSync.revokeRecoveryGrant = () => void revokes++;
  const cleared = [];
  const disclosure = recoveryDisclosure((why) => cleared.push(why));
  assert.deepEqual(listeners.map((l) => l.name), ["onRecoveryRevoked"]);
  listeners[0].listener({ reason: "slept" });
  assert.deepEqual(cleared, ["slept"]);
  disclosure.close();
  assert.equal(revokes, 1);
});

test("every recovery secret the sync sheets ask for goes through the sheet's disclosure session", async () => {
  const { readFileSync } = await import("node:fs");
  const sheets = readFileSync(new URL("../../components/settings/panes/SyncSheets.tsx", import.meta.url), "utf8");
  for (const call of ["recoveryQrCode", "recoveryWords", "copyRecoveryKit", "shareRecoveryKit"]) {
    assert.ok(sheets.includes(`disclosed(${call})`), `${call} goes through disclosed`);
    assert.ok(!new RegExp(`(?<!disclosed\\()\\b${call}\\(`).test(sheets), `${call} is never called outside disclosed`);
  }
  assert.ok(sheets.includes("disclosed(() => saveRecoveryKit(format))"));
  assert.equal(sheets.match(/useRecoveryDisclosure\(/g)?.length, 2, "both sheets that disclose open a session");
});
