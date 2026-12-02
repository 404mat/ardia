import assert from "node:assert/strict";
import { test } from "node:test";
import { passwordsAfterRefresh, passwordsLeftAfterStop, passwordsLeftByStopAfter, passwordsLeftCopy, passwordsMirroredBucket, passwordsOffered, passwordsReadyLine, passwordsStillOnPhone, passwordsTelemetry } from "./passwords.ts";
import { buildRecord, EVENT_FIELDS, recordProblems } from "./telemetrySchema.ts";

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
  assert.deepEqual(passwordsTelemetry(null, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: false, providerEnabled: false, count: 0 }, true), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 40 }, true), { passwords_mirrored_bucket: "0", autofill_provider_enabled: false });
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, true), { passwords_mirrored_bucket: "11-100", autofill_provider_enabled: true });
});

test("with sync off a launch says nothing about AutoFill, as What's Sent promises", () => {
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: true, count: 40 }, false), {});
  assert.deepEqual(passwordsTelemetry({ supported: true, providerEnabled: false, count: 0 }, false), {});
});

test("a launch carrying the password fields passes the schema, and one with a site in them does not", () => {
  const base = { legacy_import: "none", legacy_import_failures: 0, look_mode: "full", interface_style: "glass", mac_interface_style: "none", color_scheme: "match_mac", material_colors: "not_material", material_inks_fixed: 0, color_choice: "match_mac", theme_fixed_scheme: false, glass_render: "lens", page_border: false, page_corner_radius: 0, glass_clarity: "0.5", previous_session: "clean" } as const;
  const ids = { uuid: "00000000-0000-4000-8000-000000000001", installId: "00000000-0000-4000-8000-000000000002", sessionId: "00000000-0000-4000-8000-000000000003" };
  const device = { platform: "ios", appVersion: "1.0.1", osVersion: "27.0", environment: "test" } as const;
  const record = buildRecord("app_launched", { ...base, ...passwordsTelemetry({ supported: true, providerEnabled: true, count: 2 }, true) }, ids, device, Date.UTC(2026, 11, 1));
  assert.equal(record.properties.passwords_mirrored_bucket, "1-10");
  assert.equal(record.properties.autofill_provider_enabled, true);
  assert.deepEqual(recordProblems(record), []);
  assert.notDeepEqual(recordProblems({ ...record, properties: { ...record.properties, passwords_mirrored_bucket: "app.example" } }), []);
  assert.deepEqual(recordProblems(buildRecord("app_launched", base, ids, device, Date.UTC(2026, 11, 1))), [], "a phone without the module sends neither field");
});

test("a Stop Syncing that left passwords on the phone keeps saying so, with a way to try again, until they are gone", () => {
  assert.equal(passwordsLeftAfterStop(false), true);
  assert.equal(passwordsLeftAfterStop(true), false);
  assert.equal(passwordsLeftAfterStop(undefined), false, "a native Stop Syncing that reports nothing removed nothing to warn about");
  const left = { supported: true, providerEnabled: false, count: 0, leftOnPhone: true };
  assert.equal(passwordsStillOnPhone(left, false), true);
  assert.equal(passwordsStillOnPhone({ ...left, leftOnPhone: false }, true), true, "the stop's own result counts before the state catches up");
  assert.equal(passwordsStillOnPhone({ ...left, leftOnPhone: false }, false), false);
  assert.equal(passwordsStillOnPhone(null, false), false);
  for (const platform of ["ios", "android"] as const) {
    const copy = passwordsLeftCopy(platform);
    assert.ok(copy.title && copy.footer && copy.action);
    assert.doesNotMatch(`${copy.title} ${copy.footer}`, platform === "ios" ? /Android|phone’s lock/ : /iPhone|Face ID/);
  }
});

test("the row a failed Stop Syncing left clears once a later retry removed the passwords", () => {
  const left = { supported: true, providerEnabled: false, count: 0, leftOnPhone: true };
  assert.equal(passwordsLeftByStopAfter(true, left), true);
  assert.equal(passwordsLeftByStopAfter(true, { ...left, leftOnPhone: false }), false, "an automatic retry succeeded");
  assert.equal(passwordsLeftByStopAfter(true, null), true, "no fresh state yet");
  assert.equal(passwordsLeftByStopAfter(false, left), false);
});

test("a refresh that fails keeps the known leftover state, and one that reads a clean phone clears it", () => {
  const left = { supported: true, providerEnabled: true, count: 0, leftOnPhone: true };
  const before = { state: left, leftByStop: false };
  const failed = passwordsAfterRefresh(before, null);
  assert.equal(passwordsStillOnPhone(failed.state, failed.leftByStop), true, "Remove Passwords stays offered when the read fails");
  const clean = passwordsAfterRefresh(before, { ...left, leftOnPhone: false });
  assert.equal(passwordsStillOnPhone(clean.state, clean.leftByStop), false);
  assert.equal(passwordsAfterRefresh({ state: null, leftByStop: true }, null).leftByStop, true);
});
