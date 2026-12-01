import assert from "node:assert/strict";
import { after, test } from "node:test";

globalThis.__DEV__ = false;
const stub = await import("../../test-native/index.ts");
globalThis.fetch = async () => ({ status: 503 });

const client = await import("./client.ts");
const usage = await import("./usage.ts");
const { takeFileDropCounts } = await import("./fileDropCounts.ts");
const { flushLocal } = await import("./localStore.ts");
after(() => client.setSharing(false, "settings"));

const KEYS = [
  "file_drops_refused_no_page",
  "file_drops_refused_page_registered",
  "file_drops_refused_page_stripped_visible_off",
  "file_drops_refused_page_stripped_reveal_gap",
  "file_drops_refused_page_stripped_other",
  "file_drops_refused_other",
  "page_drop_types_unregistered",
  "page_drop_types_reregistered",
  "page_drop_types_other",
];

const refused = (page, epoch = client.consentEpoch()) => stub.emitAppEvent({ type: "fileDropRefused", page, epoch });
const changed = (change, epoch = client.consentEpoch()) => stub.emitEvent("engine.pageDropTypesChanged", { change, epoch });
const ZEROS = [0, 0, 0, 0, 0, 0, 0, 0, 0];

const sentUsageCounts = async () => {
  await client.saveQueueNow();
  const saved = JSON.parse(stub.docs.get("telemetry-queue.json") ?? '{"events":[]}');
  return saved.events.filter((e) => e.event === "usage_counts");
};

test("each refused file drag is counted for the hour by what was under the pointer, then the counts start again", () => {
  client.loadChoice();
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  refused("page_stripped_visible_off");
  refused("page_stripped_visible_off");
  refused("page_stripped_reveal_gap");
  refused("page_stripped_other");
  refused("page_registered");
  refused("no_page");
  assert.deepEqual(takeFileDropCounts(), {
    file_drops_refused_no_page: 1,
    file_drops_refused_page_registered: 1,
    file_drops_refused_page_stripped_visible_off: 2,
    file_drops_refused_page_stripped_reveal_gap: 1,
    file_drops_refused_page_stripped_other: 1,
    file_drops_refused_other: 0,
    page_drop_types_unregistered: 0,
    page_drop_types_reregistered: 0,
    page_drop_types_other: 0,
  });
  assert.deepEqual(Object.keys(takeFileDropCounts()), KEYS);
  assert.deepEqual(Object.values(takeFileDropCounts()), ZEROS);
});

test("a word the app doesn't know is counted as other, and sends nothing that was in the event", () => {
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  refused("/Users/someone/Desktop/invoice.pdf");
  refused("constructor");
  refused(undefined);
  assert.deepEqual(Object.values(takeFileDropCounts()), [0, 0, 0, 0, 0, 3, 0, 0, 0]);
});

test("each time a page's views stop taking drags, and each time they take them again, is counted for the hour, then the counts start again", () => {
  client.loadChoice();
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  changed("unregistered");
  changed("unregistered");
  changed("unregistered");
  changed("reregistered");
  changed("reregistered");
  assert.deepEqual(takeFileDropCounts(), {
    file_drops_refused_no_page: 0,
    file_drops_refused_page_registered: 0,
    file_drops_refused_page_stripped_visible_off: 0,
    file_drops_refused_page_stripped_reveal_gap: 0,
    file_drops_refused_page_stripped_other: 0,
    file_drops_refused_other: 0,
    page_drop_types_unregistered: 3,
    page_drop_types_reregistered: 2,
    page_drop_types_other: 0,
  });
  assert.deepEqual(Object.values(takeFileDropCounts()), ZEROS);
});

test("a change the app doesn't know is counted as other, and nothing that was in the event is kept", () => {
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  changed("/Users/someone/Desktop/invoice.pdf");
  changed("constructor");
  changed(undefined);
  stub.emitEvent("engine.pageDropTypesChanged", { epoch: client.consentEpoch(), url: "https://mail.example/compose" });
  assert.deepEqual(Object.values(takeFileDropCounts()), [0, 0, 0, 0, 0, 0, 0, 0, 4]);
});

test("a drag-type change from while sharing was off, from an earlier consent period or with no epoch isn't counted", () => {
  client.setSharing(true, "onboarding");
  const earlier = client.consentEpoch();
  client.setSharing(false, "settings");
  changed("unregistered", "");
  client.setSharing(true, "settings");
  takeFileDropCounts();
  changed("unregistered", earlier);
  changed("reregistered", earlier);
  stub.emitEvent("engine.pageDropTypesChanged", { change: "unregistered" });
  assert.deepEqual(Object.values(takeFileDropCounts()), ZEROS);
});

test("an hour with only a refused file drag still sends usage_counts, with how many by page state and nothing else about the drag", async () => {
  client.loadChoice();
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  const before = (await sentUsageCounts()).length;

  refused("page_stripped_visible_off");
  refused("page_stripped_visible_off");
  stub.emitAppEvent({
    type: "fileDropRefused",
    page: "page_stripped_visible_off",
    names: ["secret-plan.pdf"],
    path: "/Users/someone/secret-plan.pdf",
    url: "https://mail.example/compose",
    epoch: client.consentEpoch(),
  });
  usage.sessionEnding();
  const sent = await sentUsageCounts();
  assert.equal(sent.length, before + 1);
  const properties = sent.at(-1).properties;
  assert.equal(properties.file_drops_refused_page_stripped_visible_off, 3);
  assert.equal(properties.file_drops_refused_page_registered, 0);
  assert.equal(properties.file_drops_refused_no_page, 0);
  assert.doesNotMatch(JSON.stringify(sent), /secret-plan|someone|\/Users|mail\.example/);

  usage.sessionEnding();
  assert.equal((await sentUsageCounts()).length, before + 1, "an hour with no refused drag sends nothing more");
});

test("a refused file drag from while sharing was off, from an earlier consent period or with no epoch isn't counted, and nothing of it is kept", async () => {
  client.setSharing(true, "onboarding");
  const earlier = client.consentEpoch();
  client.setSharing(false, "settings");
  refused("page_registered", "");
  client.setSharing(true, "settings");
  takeFileDropCounts();
  refused("page_registered", earlier);
  stub.emitAppEvent({ type: "fileDropRefused", page: "page_registered" });
  assert.deepEqual(Object.values(takeFileDropCounts()), ZEROS);
  await flushLocal();
  assert.deepEqual(stub.telemetryLocal.records().filter((r) => r.event === "usage_counts" && r.properties.file_drops_refused_page_registered > 0), []);
});

test("an hour with only drag-type changes still sends usage_counts, with how many of each and nothing else about the page", async () => {
  client.loadChoice();
  client.setSharing(true, "onboarding");
  takeFileDropCounts();
  const before = (await sentUsageCounts()).length;

  changed("unregistered");
  changed("reregistered");
  changed("reregistered");
  stub.emitEvent("engine.pageDropTypesChanged", { change: "reregistered", views: 4, url: "https://mail.example/compose", epoch: client.consentEpoch() });
  usage.sessionEnding();
  const sent = await sentUsageCounts();
  assert.equal(sent.length, before + 1);
  const properties = sent.at(-1).properties;
  assert.equal(properties.page_drop_types_unregistered, 1);
  assert.equal(properties.page_drop_types_reregistered, 3);
  assert.equal(properties.file_drops_refused_page_registered, 0);
  assert.doesNotMatch(JSON.stringify(sent), /mail\.example|views/);

  usage.sessionEnding();
  assert.equal((await sentUsageCounts()).length, before + 1, "an hour with no change sends nothing more");
});
