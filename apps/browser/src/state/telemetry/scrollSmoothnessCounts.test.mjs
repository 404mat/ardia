import assert from "node:assert/strict";
import { after, beforeEach, test } from "node:test";

globalThis.__DEV__ = false;
const stub = await import("../../test-native/index.ts");
globalThis.fetch = async () => ({ status: 503 });

const client = await import("./client.ts");
const usage = await import("./usage.ts");
const { useBrowser } = await import("../browser/store.ts");
const { useLifecycle } = await import("../tabs/sleepingTabs.ts");
const { sampleBatterySaverTime, sampleScrollSmoothness, startScrollSmoothness, takeScrollSmoothnessCounts, SCROLL_SAMPLE_MS } = await import("./scrollSmoothnessCounts.ts");

client.loadChoice();
client.setSharing(true, "settings");
after(() => client.setSharing(false, "settings"));

let reads = 0;
const engineSays = (reply) => {
  globalThis.acTestScrollSmoothness = () => {
    reads++;
    return typeof reply === "function" ? reply() : reply;
  };
};
const setup = ({ batterySaver, autohide }) => {
  useLifecycle.setState({ batterySaver });
  useBrowser.setState((s) => ({ settings: { ...s.settings, hideToolbarWhileScrolling: autohide } }));
};
const queuedUsage = () => JSON.parse(stub.docs.get("telemetry-queue.json") ?? '{"events":[]}').events.filter((e) => e.event === "usage_counts" && "scroll_spans" in (e.properties ?? {}));

beforeEach(async () => {
  client.setSharing(true, "settings");
  engineSays({ sequences: 0, janky: 0 });
  setup({ batterySaver: false, autohide: false });
  await sampleScrollSmoothness(client.consentToken());
  takeScrollSmoothnessCounts();
  reads = 0;
});

test("scroll spans and janky spans are counted by Battery Saver and by toolbar auto-hide as they were when the engine was read", async () => {
  setup({ batterySaver: true, autohide: false });
  engineSays({ sequences: 12, janky: 3 });
  await sampleScrollSmoothness(client.consentToken());
  setup({ batterySaver: false, autohide: true });
  engineSays({ sequences: 5, janky: 0 });
  await sampleScrollSmoothness(client.consentToken());
  assert.deepEqual(takeScrollSmoothnessCounts(), {
    scroll_spans: 17,
    scroll_spans_janky: 3,
    scroll_spans_battery_saver_on: 12,
    scroll_spans_janky_battery_saver_on: 3,
    scroll_spans_battery_saver_off: 5,
    scroll_spans_autohide_on: 5,
    scroll_spans_autohide_off: 12,
    scroll_spans_janky_autohide_off: 3,
  });
});

test("taking the counts empties them, and a read with no scroll spans adds nothing", async () => {
  engineSays({ sequences: 4, janky: 4 });
  await sampleScrollSmoothness(client.consentToken());
  assert.equal(takeScrollSmoothnessCounts().scroll_spans, 4);
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
  engineSays({ sequences: 0, janky: 0 });
  await sampleScrollSmoothness(client.consentToken());
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
});

test("an engine reply that is not counts is never turned into a count", async () => {
  for (const reply of [null, undefined, {}, { sequences: "7", janky: "3" }, { sequences: -2, janky: 5 }, { sequences: NaN, janky: 1 }, { sequences: 2.9, janky: 40 }]) {
    engineSays(reply);
    await sampleScrollSmoothness(client.consentToken());
  }
  assert.deepEqual(takeScrollSmoothnessCounts(), {
    scroll_spans: 2,
    scroll_spans_janky: 2,
    scroll_spans_battery_saver_off: 2,
    scroll_spans_janky_battery_saver_off: 2,
    scroll_spans_autohide_off: 2,
    scroll_spans_janky_autohide_off: 2,
  });
});

test("a read that fails counts nothing and throws nothing", async () => {
  engineSays(() => {
    throw new Error("engine too old: no ac_scroll_smoothness");
  });
  await sampleScrollSmoothness(client.consentToken());
  engineSays(() => Promise.reject(new Error("engine too old")));
  await sampleScrollSmoothness(client.consentToken());
  assert.equal(reads, 2);
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
});

test("minutes with Battery Saver on are added from the timer's ticks, and a long gap adds at most two intervals", () => {
  const start = 1_000_000;
  useLifecycle.setState({ batterySaver: false });
  sampleBatterySaverTime(client.consentToken(), start);
  sampleBatterySaverTime(client.consentToken(), start + SCROLL_SAMPLE_MS);
  useLifecycle.setState({ batterySaver: true });
  sampleBatterySaverTime(client.consentToken(), start + 2 * SCROLL_SAMPLE_MS);
  sampleBatterySaverTime(client.consentToken(), start + 3 * SCROLL_SAMPLE_MS);
  assert.deepEqual(takeScrollSmoothnessCounts(), { battery_saver_minutes: 2 });
  sampleBatterySaverTime(client.consentToken(), start + 3 * SCROLL_SAMPLE_MS + 6 * 3_600_000);
  assert.deepEqual(takeScrollSmoothnessCounts(), { battery_saver_minutes: 2 });
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
});

test("with sharing off nothing is read or counted, and scrolling from before sharing came back on is not counted", async () => {
  client.setSharing(false, "settings");
  engineSays({ sequences: 9, janky: 9 });
  await sampleScrollSmoothness(client.consentToken());
  sampleBatterySaverTime(client.consentToken(), 5_000_000);
  useLifecycle.setState({ batterySaver: true });
  sampleBatterySaverTime(client.consentToken(), 5_000_000 + SCROLL_SAMPLE_MS);
  assert.equal(reads, 0);
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
  client.setSharing(true, "settings");
  await sampleScrollSmoothness(client.consentToken());
  assert.deepEqual(takeScrollSmoothnessCounts(), {}, "the first read of a new period holds scrolling from before it");
  engineSays({ sequences: 3, janky: 1 });
  await sampleScrollSmoothness(client.consentToken());
  assert.equal(takeScrollSmoothnessCounts().scroll_spans, 3);
});

test("a read that finishes after sharing was turned off counts nothing", async () => {
  engineSays(() => {
    client.setSharing(false, "settings");
    return { sequences: 8, janky: 2 };
  });
  await sampleScrollSmoothness(client.consentToken());
  client.setSharing(true, "settings");
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
});

test("the usage_counts event carries the scroll counts, and a report with nothing to say carries none", async () => {
  setup({ batterySaver: true, autohide: true });
  engineSays({ sequences: 20, janky: 7 });
  await sampleScrollSmoothness(client.consentToken());
  usage.emitWindowUsage(client.consentNow());
  await client.saveQueueNow();
  const sent = queuedUsage();
  assert.equal(sent.length, 1);
  assert.deepEqual(
    Object.fromEntries(Object.entries(sent[0].properties).filter(([key]) => key.startsWith("scroll_spans") || key === "battery_saver_minutes")),
    {
      scroll_spans: 20,
      scroll_spans_janky: 7,
      scroll_spans_battery_saver_on: 20,
      scroll_spans_janky_battery_saver_on: 7,
      scroll_spans_autohide_on: 20,
      scroll_spans_janky_autohide_on: 7,
    },
  );
  usage.emitWindowUsage(client.consentNow());
  await client.saveQueueNow();
  assert.equal(queuedUsage().length, 1);
});

test("starting the sampler reads and discards what the engine counted before it, then counts only what comes after", async () => {
  const started = [];
  const realSetInterval = globalThis.setInterval;
  globalThis.setInterval = (fn, ms) => void started.push(ms);
  engineSays({ sequences: 9, janky: 6 });
  try {
    startScrollSmoothness();
  } finally {
    globalThis.setInterval = realSetInterval;
  }
  await new Promise((resolve) => setTimeout(resolve, 0));
  assert.deepEqual(started, [SCROLL_SAMPLE_MS]);
  assert.equal(reads, 1);
  assert.deepEqual(takeScrollSmoothnessCounts(), {});
  engineSays({ sequences: 2, janky: 1 });
  await sampleScrollSmoothness(client.consentToken());
  assert.equal(takeScrollSmoothnessCounts().scroll_spans, 2);
});
