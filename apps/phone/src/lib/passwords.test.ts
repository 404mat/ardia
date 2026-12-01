import assert from "node:assert/strict";
import { test } from "node:test";
import { passwordsMirroredBucket, passwordsOffered, passwordsReadyLine, passwordsTelemetry } from "./passwords.ts";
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

test("a phone without the module sends no password fields, and one with AutoFill off sends an empty bucket", () => {
  assert.deepEqual(passwordsTelemetry(null), {});
  assert.deepEqual(passwordsTelemetry({ supported: false, providerEnabled: false, count: 0 }), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 40 }), { passwords_mirrored_bucket: "0", autofill_provider_enabled: false });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }), { passwords_mirrored_bucket: "11-100", autofill_provider_enabled: true });
});
