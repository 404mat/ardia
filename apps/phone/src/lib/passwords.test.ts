import assert from "node:assert/strict";
import { test } from "node:test";
import { latestWins, passwordsCopy, passwordsLeftCopy, passwordsMirroredBucket, passwordsOffered, passwordsReadyLine, passwordsStillOnPhone, passwordsTelemetry, whenSettled } from "./passwords.ts";
import { EVENT_FIELDS } from "./telemetrySchema.ts";

test("the mirrored count is sent only as a coarse bucket", () => {
  assert.deepEqual([0, -3, Number.NaN, 1, 10, 11, 100, 101, 1000, 1001, 50_000].map(passwordsMirroredBucket), ["0", "0", "0", "1-10", "1-10", "11-100", "11-100", "101-1000", "101-1000", "1000+", "1000+"]);
  const rule = EVENT_FIELDS.app_launched.passwords_mirrored_bucket;
  for (const count of [0, 5, 50, 500, 5000]) assert.ok(rule.values.includes(passwordsMirroredBucket(count)));
});

test("Passwords shows only on a phone that can fill them, with sync on", () => {
  const ready = { supported: true, providerEnabled: true, count: 3 };
  assert.equal(passwordsOffered(ready, true), true);
  assert.equal(passwordsOffered(ready, false), false);
  assert.equal(passwordsOffered({ ...ready, supported: false }, true), false);
  assert.equal(passwordsOffered(null, true), false);
});

test("the ready line counts what the phone can fill, and asks for AutoFill while it is off", () => {
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0 }), /Turn on AutoFill/);
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 1 }), "1 password from your Mac is ready.");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 1200 }), "1,200 passwords from your Mac are ready.");
});

test("Android's switch says what it fills and asks for a screen lock when there is none", () => {
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0 }, "android"), "Fills only in Ardia’s own tabs.");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 0, needsScreenLock: true }, "android"), "Set a screen lock on this phone to fill passwords.");
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: true, count: 2 }, "android"), "2 passwords from your desktop are ready.");
  assert.match(passwordsCopy("android").footerOn, /every synced profile/);
  assert.match(passwordsCopy("android").footerOn, /never offers them to other apps/);
});

test("Android says when a switch-off could not remove what this phone holds, and offers the retry instead of turning on", () => {
  assert.equal(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, leftOnPhone: true }, "android"), "Passwords are still on this phone. Remove them below.");
  assert.equal(passwordsStillOnPhone({ supported: true, providerEnabled: false, count: 0, leftOnPhone: true }), true);
  assert.equal(passwordsStillOnPhone({ supported: false, providerEnabled: false, count: 0, leftOnPhone: true }), true, "after Stop Syncing the Passwords page is gone but the notice still shows on the Sync page");
  assert.equal(passwordsStillOnPhone({ supported: true, providerEnabled: false, count: 0 }), false);
  assert.equal(passwordsStillOnPhone(null), false);
  const left = passwordsLeftCopy("android");
  assert.equal(left.action, "Remove Passwords");
  assert.doesNotMatch(left.footer + left.title, /Mac/);
  assert.match(left.footer, /also turns off filling/, "removing them turns the switch off, so the passwords aren't fetched again at once");
});

test("Android tells a phone whose lock can't be checked right now to try later, not to set one", () => {
  const line = passwordsReadyLine({ supported: true, providerEnabled: true, count: 0, lockUnavailable: true }, "android");
  assert.match(line, /Try again later/);
  assert.doesNotMatch(line, /Set a screen lock/);
});

test("Android says when turning off could not be saved", () => {
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, offNotSaved: true }, "android"), /couldn’t save this setting/);
});

test("a phone without the module sends no password fields, and one with AutoFill off sends an empty bucket", () => {
  assert.deepEqual(passwordsTelemetry(null, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: false, providerEnabled: false, count: 0 }, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 40 }, true), { passwords_mirrored_bucket: "0", autofill_provider_enabled: false });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, true), { passwords_mirrored_bucket: "11-100", autofill_provider_enabled: true });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, false), {});
});

test("the launch report waits for sync to load before it reads whether sync is on, but not past its deadline", async () => {
  let state = { loaded: false, enabled: false };
  const listeners = new Set<() => void>();
  const subscribe = (listener: () => void) => {
    listeners.add(listener);
    return () => listeners.delete(listener);
  };
  const waiting = whenSettled(() => state, (s) => s.loaded, subscribe, 5_000);
  state = { loaded: true, enabled: true };
  for (const listener of [...listeners]) listener();
  assert.deepEqual(await waiting, { loaded: true, enabled: true });
  assert.equal(listeners.size, 0);
  assert.deepEqual(await whenSettled(() => state, (s) => s.loaded, subscribe, 5_000), { loaded: true, enabled: true });
  const never = await whenSettled(() => ({ loaded: false }), (s) => s.loaded, subscribe, 1);
  assert.deepEqual(never, { loaded: false });
  assert.equal(listeners.size, 0);
});

test("a passwords read that started before a newer state, or failed, never replaces it", async () => {
  const written: string[] = [];
  const writes = latestWins<string>((value) => written.push(value));
  let finishOld: (value: string | null) => void = () => undefined;
  const old = writes.read(() => new Promise<string | null>((resolve) => (finishOld = resolve)));
  writes.pushed("removed, left on phone");
  finishOld("filling on");
  assert.equal(await old, "filling on", "the caller still gets what it read");
  assert.deepEqual(written, ["removed, left on phone"]);
  assert.equal(await writes.read(async () => null), null);
  assert.deepEqual(written, ["removed, left on phone"], "a failed read keeps the last state");
  await writes.read(async () => "fresh");
  assert.deepEqual(written, ["removed, left on phone", "fresh"]);
});

test("Android says when turning filling on could not be saved", () => {
  assert.match(passwordsReadyLine({ supported: true, providerEnabled: false, count: 0, saveFailed: true }, "android"), /couldn’t save this setting, so filling is still off/);
});
