import { test } from "node:test";
import assert from "node:assert/strict";

import { SESSION_SECRET } from "../src/auth.ts";
import { Controller, VERIFY_EMAIL } from "../src/controller.ts";
import type { Login } from "../src/items.ts";
import { STATE_KEY } from "../src/vault.ts";
import type { LocalState } from "../src/vault.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const PASSWORD = "correct horse battery staple";
const EMAIL = "setup@example.com";

type Disk = { secrets: ReturnType<typeof memorySecrets>; storage: ReturnType<typeof memoryStorage> };

async function launch(fetch: (request: Request) => Promise<Response>, disk: Disk = { secrets: memorySecrets(), storage: memoryStorage() }) {
  const controller = new Controller({ http: fromFetch(fetch), backend, ...disk, clipboard: memoryClipboard(), activeUrl: () => null, now: clock().now });
  await controller.start();
  if (controller.phase === "signedOut") await controller.configure("https://vault.test");
  return { controller, disk };
}

const stateOf = (disk: Disk) => disk.storage.data.get(STATE_KEY) as LocalState | null | undefined;

test("a vault key the server refuses until the email is verified is never kept, so every device ends up on the server's key", async () => {
  const server = new FakeServer();
  server.unverified.add(EMAIL);
  const a = await launch(server.fetch);
  await a.controller.signUp(EMAIL, PASSWORD);
  assert.equal(a.controller.error, VERIFY_EMAIL);
  assert.equal(a.controller.phase, "signedOut");
  assert.equal(stateOf(a.disk)?.key ?? null, null);
  assert.equal(a.disk.secrets.data.has(SESSION_SECRET), false);
  assert.equal(server.user(EMAIL).key, null);

  const restarted = await launch(server.fetch, a.disk);
  assert.equal(restarted.controller.phase, "signedOut");
  await restarted.controller.unlock(PASSWORD);
  assert.match(restarted.controller.error ?? "", /sign in first/);
  const requests = server.seen.length;
  await restarted.controller.sync();
  assert.equal(server.seen.length, requests);

  await restarted.controller.signIn(EMAIL, PASSWORD);
  assert.equal(restarted.controller.error, VERIFY_EMAIL);
  assert.equal(restarted.controller.phase, "signedOut");

  server.unverified.delete(EMAIL);
  await restarted.controller.signIn(EMAIL, PASSWORD);
  assert.equal(restarted.controller.error, null);
  assert.equal(restarted.controller.phase, "unlocked");
  const uploaded = server.user(EMAIL).key;
  assert.ok(uploaded);
  assert.equal(stateOf(restarted.disk)?.key?.wrappedKey, uploaded.wrappedKey);
  const saved = await restarted.controller.save("login", { title: "Bank", username: "me", password: "from-a", urls: ["https://bank.example"] });
  assert.ok(saved);

  const b = await launch(server.fetch);
  await b.controller.signIn(EMAIL, PASSWORD);
  assert.equal(b.controller.error, null);
  assert.equal(stateOf(b.disk)?.key?.wrappedKey, uploaded.wrappedKey);
  assert.equal((b.controller.item(saved.id)?.data as Login).password, "from-a");
});

test("when another device uploads the vault key first, signing in adopts that key instead of keeping a second one", async () => {
  const server = new FakeServer();
  const first = await launch(server.fetch);
  await first.controller.signUp(EMAIL, PASSWORD);
  const winner = server.user(EMAIL).key!;
  const saved = await first.controller.save("login", { title: "Mail", username: "me", password: "from-first", urls: ["https://mail.example"] });
  assert.ok(saved);
  let hidden = true;
  const racing = async (request: Request) => {
    const url = new URL(request.url);
    if (hidden && url.pathname === "/api/v1/vault/key" && request.method === "GET") {
      hidden = false;
      return new Response(JSON.stringify({ error: "no key" }), { status: 404 });
    }
    return server.fetch(request);
  };
  const second = await launch(racing);
  await second.controller.signIn(EMAIL, PASSWORD);
  assert.equal(second.controller.error, null);
  assert.equal(second.controller.phase, "unlocked");
  assert.deepEqual(server.user(EMAIL).key, winner);
  assert.equal(stateOf(second.disk)?.key?.wrappedKey, winner.wrappedKey);
  assert.equal((second.controller.item(saved.id)?.data as Login).password, "from-first");
});
