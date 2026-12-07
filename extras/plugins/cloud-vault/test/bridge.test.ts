import { test } from "node:test";
import assert from "node:assert/strict";

import { relay, senderOf } from "../ext/relay.js";
import { handleMessage } from "../src/bridge.ts";
import type { BridgeMessage } from "../src/bridge.ts";
import { Controller } from "../src/controller.ts";
import { CryptoQueue } from "../src/rpc.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const SENDER = { url: "https://github.com/login", frameId: 0, tabActive: true };

async function unlockedController() {
  const server = new FakeServer();
  const time = clock();
  const controller = new Controller({
    http: fromFetch(server.fetch),
    backend,
    secrets: memorySecrets(),
    storage: memoryStorage(),
    clipboard: memoryClipboard(),
    activeUrl: () => "https://github.com/login",
    now: time.now,
  });
  await controller.start();
  await controller.configure("https://vault.test");
  await controller.signUp("bridge@example.com", "correct horse battery staple");
  const saved = await controller.save("login", { title: "GitHub", username: "octo", password: "gh-pass", urls: ["https://github.com"] });
  return { controller, saved: saved!, time };
}

function harness() {
  const replies: [number, number, unknown][] = [];
  const notices: string[] = [];
  const queue = new CryptoQueue((client, requestId, payload) => replies.push([client, requestId, payload]));
  const out = { reply: (client: number, requestId: number, payload: unknown) => replies.push([client, requestId, payload]), notify: (title: string) => notices.push(title) };
  return { replies, notices, queue, out };
}

const message = (topic: string, payload: unknown, source: BridgeMessage["source"] = "background", requestId: number | null = 1): BridgeMessage => ({
  client: 4,
  topic,
  payload,
  source,
  requestId,
});

test("the plugin refuses every request that didn't come from its companion's background", async () => {
  const { controller, saved } = await unlockedController();
  const { replies, queue, out } = harness();
  await handleMessage(message("autofill.fill", { sender: SENDER, itemId: saved.id }, "content"), controller, queue, out);
  await handleMessage(message("crypto.wait", {}, "content", 9), controller, queue, out);
  assert.deepEqual(replies, [
    [4, 1, { ok: false, reason: "Cloud Vault only answers its companion" }],
    [4, 9, { ok: false, reason: "Cloud Vault only answers its companion" }],
  ]);
  assert.equal(queue.ready, false);
});

test("background requests query, fill and capture through the broker", async () => {
  const { controller, saved } = await unlockedController();
  const { replies, notices, queue, out } = harness();
  await handleMessage(message("autofill.query", { sender: SENDER }), controller, queue, out);
  await handleMessage(message("autofill.fill", { sender: SENDER, itemId: saved.id }, "background", 2), controller, queue, out);
  await handleMessage(message("autofill.capture", { sender: SENDER, username: "new", password: "pw" }, "background", 3), controller, queue, out);
  await handleMessage(message("nonsense", {}, "background", 4), controller, queue, out);
  assert.deepEqual((replies[0][2] as { candidates: { id: string }[] }).candidates.map((candidate) => candidate.id), [saved.id]);
  assert.deepEqual(replies[1][2], { ok: true, username: "octo", password: "gh-pass", totp: null });
  assert.deepEqual(replies[2][2], { ok: true, saved: "new" });
  assert.equal((replies[3][2] as { ok: boolean }).ok, false);
  assert.deepEqual(notices, ["Save login?"]);
  await handleMessage(message("crypto.wait", {}, "background", 5), controller, queue, out);
  assert.equal(queue.ready, true);
});

test("ticks from the companion drive idle lock", async () => {
  const { controller, time } = await unlockedController();
  const { queue, out } = harness();
  await handleMessage(message("activity", {}, "background", null), controller, queue, out);
  time.advance(16 * 60 * 1000);
  await handleMessage(message("tick", {}, "background", null), controller, queue, out);
  assert.equal(controller.phase, "locked");
});

test("the companion stamps each page request with the browser's own sender facts", async () => {
  assert.deepEqual(senderOf({ url: "https://github.com/login", origin: "https://github.com", frameId: 0 }, true), SENDER);
  assert.equal(senderOf({ url: "https://github.com/login", origin: "https://evil.example", frameId: 0 }, true), null);
  assert.equal(senderOf({ url: "not a url", frameId: 0 }, true), null);
  assert.deepEqual(senderOf({ url: "https://x.example/" }, false), { url: "https://x.example/", frameId: -1, tabActive: false });
  const requests: [string, unknown][] = [];
  const sent: string[] = [];
  const handle = relay({
    request: async (topic: string, payload: unknown) => {
      requests.push([topic, payload]);
      return { ok: true };
    },
    send: (topic: string) => sent.push(topic),
    focused: async () => true,
  });
  const tab = { active: true, windowId: 1 };
  await handle({ type: "fill", itemId: "abc", url: "https://evil.example" }, { url: "https://github.com/login", frameId: 0, tab });
  await handle({ type: "capture", username: "octo", password: "p".repeat(9000) }, { url: "https://github.com/login", frameId: 0, tab });
  assert.deepEqual(await handle({ type: "steal" }, { url: "https://github.com/login", frameId: 0, tab }), { ok: false, reason: "unknown request" });
  await handle({ type: "activity" }, { url: "https://github.com/login", frameId: 0, tab });
  assert.deepEqual(requests[0], ["autofill.fill", { sender: SENDER, itemId: "abc" }]);
  assert.equal(((requests[1][1] as { password: string }).password).length, 4096);
  assert.deepEqual(sent, ["activity"]);
  assert.deepEqual(await handle(null, { url: "https://github.com", frameId: 0, tab }), { ok: false, reason: "unknown request" });
});
