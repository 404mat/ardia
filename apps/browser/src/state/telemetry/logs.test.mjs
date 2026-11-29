import assert from "node:assert/strict";
import { after, test } from "node:test";

globalThis.__DEV__ = false;
const stub = await import("../../test-native/index.ts");
Object.assign(stub.appInfo, { appVersion: "0.3.0", appBuild: "300", osVersion: "27.0.1", arch: "arm64", isolatedInstance: false });
stub.docs.set("telemetry.json", JSON.stringify({ version: 1, sharing: true, decidedAt: 1, askDoneAt: 1, installId: "install-1", crashCursor: 0, lastVersion: "0.3.0", sessionOpen: false }));
globalThis.fetch = async () => ({ status: 503 });

const client = await import("./client.ts");
const local = await import("./localStore.ts");
const { recordLog } = await import("./logs.ts");
client.startClient();
after(() => {
  client.setSharing(false, "settings");
  local.flushLocal();
});

const queued = () => JSON.parse(stub.docs.get("telemetry-queue.json") ?? '{"events":[],"logs":[]}');
const attributesOf = (log) => Object.fromEntries(log.attributes.map((a) => [a.key, a.value.stringValue]));

test("an Error after the label queues its type, message and code, cleaned", () => {
  const error = Object.assign(new Error("release of tab 1234567 failed for https://example.com/a at /Users/me/host.ts"), { code: "ERR_HOST_GONE" });
  recordLog("error", ["[ardia host] release failed", error], client.consentToken());
  client.saveQueueNow();
  const log = queued().logs.at(-1);
  const attributes = attributesOf(log);
  assert.equal(attributes.error_type, "Error");
  assert.equal(attributes.error_message, "release of tab <n> failed for <url> at <path>");
  assert.equal(attributes.error_code, "ERR_HOST_GONE");
  assert.doesNotMatch(JSON.stringify(log), /example\.com|1234567|\/Users\/me/);
  local.flushLocal();
  const record = stub.telemetryLocal.records().findLast((r) => r.kind === "log");
  assert.equal(record.message, "[ardia host] release failed");
  assert.equal(record.attributes.error_message, "release of tab <n> failed for <url> at <path>");
  assert.equal(record.attributes.error_code, "ERR_HOST_GONE");
});

test("an Error with no message or no usable code adds only what it has", () => {
  recordLog("error", ["[ardia host]", Object.assign(new TypeError(""), { code: "not a code!" })], client.consentToken());
  client.saveQueueNow();
  const attributes = attributesOf(queued().logs.at(-1));
  assert.equal(attributes.error_type, "TypeError");
  assert.ok(!("error_message" in attributes));
  assert.ok(!("error_code" in attributes));
});

test("a log line with no Error keeps error_type none and gets no message or code", () => {
  recordLog("warn", ["a plain warning", { code: "X" }, "detail"], client.consentToken());
  client.saveQueueNow();
  const attributes = attributesOf(queued().logs.at(-1));
  assert.equal(attributes.error_type, "none");
  assert.ok(!("error_message" in attributes));
  assert.ok(!("error_code" in attributes));
});

test("one label with two different reasons is queued twice, the same reason only once", () => {
  const before = queued().logs.length;
  recordLog("error", ["[ardia host] release failed", new Error("No owned live tab")], client.consentToken());
  recordLog("error", ["[ardia host] release failed", new Error("No owned live tab")], client.consentToken());
  client.saveQueueNow();
  assert.equal(queued().logs.length, before + 1);
  recordLog("error", ["[ardia host] release failed", new Error("Tab is closing")], client.consentToken());
  client.saveQueueNow();
  const logs = queued().logs;
  assert.equal(logs.length, before + 2);
  assert.equal(attributesOf(logs.at(-2)).error_message, "No owned live tab");
  assert.equal(attributesOf(logs.at(-1)).error_message, "Tab is closing");
});

const geoipOf = (log) => log.attributes.find((a) => a.key === "$geoip_disable")?.value;

test("every queued log record opts out of GeoIP, as events do", () => {
  recordLog("error", ["geoip opt-out label", new Error("x")], client.consentToken());
  client.saveQueueNow();
  const log = queued().logs.find((l) => l.body.stringValue === "geoip opt-out label");
  assert.deepEqual(geoipOf(log), { boolValue: true });
  local.flushLocal();
  const record = stub.telemetryLocal.records().findLast((r) => r.kind === "log" && r.message === "geoip opt-out label");
  assert.equal(record.attributes.$geoip_disable, true);
});

test("the distinct log lines are still capped at 40", () => {
  for (let i = 0; i < 60; i++) recordLog("error", [`distinct label ${"abcdefghij"[i % 10]}${"klmnopqrst"[Math.floor(i / 10)]}`, new Error("x")], client.consentToken());
  client.saveQueueNow();
  assert.equal(queued().logs.length, 40);
});

test("a caller's attributes can't turn the GeoIP opt-out off", () => {
  client.queueLog("warn", "geoip override attempt", { $geoip_disable: false, error_type: "none" }, client.consentToken());
  client.saveQueueNow();
  const log = queued().logs.find((l) => l.body.stringValue === "geoip override attempt");
  assert.deepEqual(geoipOf(log), { boolValue: true });
  assert.equal(log.attributes.filter((a) => a.key === "$geoip_disable").length, 1);
});

test("the opt-out survives the wire encoding the collector reads", async () => {
  const { logsBody } = await import("./requestContext.ts");
  const sent = JSON.parse(logsBody(queued().logs)).resourceLogs[0].scopeLogs[0];
  assert.equal(sent.scope.name, "ardia.app");
  assert.ok(sent.logRecords.length > 0);
  for (const log of sent.logRecords) assert.deepEqual(geoipOf(log), { boolValue: true });
});
