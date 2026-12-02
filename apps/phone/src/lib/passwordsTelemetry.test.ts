import assert from "node:assert/strict";
import { test } from "node:test";
import { PASSWORDS_MIRRORED_BUCKETS } from "./passwords.ts";
import { PASSWORDS_COUNTED, PASSWORDS_LAUNCH_FIELDS } from "./passwordsTelemetry.ts";
import { COUNTED, counted, emptyDay, EVENT_FIELDS, parseDaily, usageProps } from "./telemetrySchema.ts";

test("the password and AutoFill counters are daily counters with their exact names", () => {
  assert.deepEqual([...PASSWORDS_COUNTED], ["autofill_fills_suggestion", "autofill_fills_list", "autofill_auth_cancelled", "autofill_auth_failed", "passwords_open_failed", "passwords_store_failed"]);
  for (const field of PASSWORDS_COUNTED) assert.ok((COUNTED as readonly string[]).includes(field), field);
});

test("a new day starts every password counter at zero and a count survives the round trip", () => {
  const day = emptyDay("2026-12-02");
  for (const field of PASSWORDS_COUNTED) assert.equal(day[field], 0, field);
  const { state } = counted(day, "passwords_open_failed", "2026-12-02");
  assert.equal(state.passwords_open_failed, 1);
  assert.equal(parseDaily(JSON.stringify(state))?.passwords_open_failed, 1);
  assert.equal(parseDaily(JSON.stringify({ ...state, autofill_auth_failed: -3 }))?.autofill_auth_failed, 0);
  assert.equal(usageProps(state).passwords_open_failed, 1);
  assert.equal(usageProps(state).autofill_fills_list, 0);
});

test("the launch event's password fields keep their rules", () => {
  assert.deepEqual(PASSWORDS_LAUNCH_FIELDS, {
    passwords_mirrored_bucket: { kind: "enum", values: PASSWORDS_MIRRORED_BUCKETS, onlyWhereOffered: true },
    autofill_provider_enabled: { kind: "flag", onlyWhereOffered: true },
  });
  assert.deepEqual([...PASSWORDS_MIRRORED_BUCKETS], ["0", "1-10", "11-100", "101-1000", "1000+"]);
  assert.equal(EVENT_FIELDS.app_launched.passwords_mirrored_bucket, PASSWORDS_LAUNCH_FIELDS.passwords_mirrored_bucket);
  assert.equal(EVENT_FIELDS.app_launched.autofill_provider_enabled, PASSWORDS_LAUNCH_FIELDS.autofill_provider_enabled);
});
