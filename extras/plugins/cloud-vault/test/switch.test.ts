import { test } from "node:test";
import assert from "node:assert/strict";

import { SESSION_SECRET } from "../src/auth.ts";
import type { CryptoBackend } from "../src/backend.ts";
import { CLIPBOARD_CLEAR_MS, Controller } from "../src/controller.ts";
import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { PASSWORD, device, gatedBackend } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const SITE = (title: string, password: string) => ({ title, username: "me", password, urls: ["https://bank.example"] });

async function app(server: FakeServer, crypto: CryptoBackend = backend, time = clock()) {
  const clipboard = memoryClipboard();
  const secrets = memorySecrets();
  const controller = new Controller({ http: fromFetch(server.fetch), backend: crypto, secrets, storage: memoryStorage(), clipboard, activeUrl: () => null, now: time.now });
  await controller.start();
  await controller.configure("https://vault.test");
  return { controller, clipboard, secrets, time };
}

async function account(server: FakeServer, email: string, notes: string[] = []) {
  const { controller } = await app(server);
  await controller.signUp(email, PASSWORD);
  for (const title of notes) await controller.save("note", { title, body: "x" });
  await controller.signOut();
}

test("a sync still running for one account never reaches or writes into the account signing in next", async () => {
  const server = new FakeServer();
  await account(server, "bob@example.com", ["bob 1", "bob 2", "bob 3"]);
  const { controller } = await app(server);
  await controller.signUp("alice@example.com", PASSWORD);
  await controller.save("note", { title: "alice synced", body: "x" });
  const alice = controller.vault!;
  const aliceToken = controller.api.token;
  const started = controller.epoch;
  let reached: () => void = () => {};
  const arrived = new Promise<void>((done) => (reached = done));
  server.beforeReply = async (path) => {
    if (path !== "/api/v1/vault/items") return;
    server.beforeReply = null;
    reached();
    while (controller.epoch === started && controller.api.token === aliceToken) await new Promise((done) => setImmediate(done));
  };
  const saving = controller.save("note", { title: "alice secret", body: "only alice" });
  await arrived;
  const secretId = Object.keys(alice.state.pending)[0]!;
  const aliceCursor = alice.state.cursor;
  await Promise.all([saving, controller.signIn("bob@example.com", PASSWORD)]);
  const owner = (token: string) => server.sessions.get(token);
  for (const entry of server.seen.filter((seen) => seen.path.startsWith("/api/v1/vault/"))) {
    if (entry.body.includes(secretId)) assert.equal(owner(entry.token), "alice@example.com");
  }
  assert.equal(server.user("bob@example.com").items.has(secretId), false);
  assert.equal(alice.state.userId, server.user("alice@example.com").id);
  assert.equal(alice.state.cursor, aliceCursor);
  assert.ok(Object.keys(alice.state.envelopes).every((id) => server.user("alice@example.com").items.has(id)));
  assert.equal(controller.vault?.state.userId, server.user("bob@example.com").id);
  assert.deepEqual(controller.list("").map((summary) => summary.title).sort(), ["bob 1", "bob 2", "bob 3"]);
});

for (const flow of ["signIn", "signUp"] as const) {
  test(`locking while ${flow} derives the master key keeps the vault locked and stores no session`, async () => {
    const server = new FakeServer();
    const email = `${flow.toLowerCase()}-lock@example.com`;
    if (flow === "signIn") await account(server, email);
    const gate = gatedBackend();
    const { controller, secrets } = await app(server, gate.backend);
    const sessions = server.sessions.size;
    gate.hold("pbkdf2");
    const pending = flow === "signIn" ? controller.signIn(email, PASSWORD) : controller.signUp(email, PASSWORD);
    const held = await gate.next("pbkdf2");
    controller.lock();
    held.release();
    await pending;
    assert.notEqual(controller.phase, "unlocked");
    assert.equal(controller.vault, null);
    assert.equal(controller.api.token, null);
    assert.equal(await secrets.get(SESSION_SECRET), null);
    assert.equal(server.sessions.size, sessions);
    if (flow === "signUp") assert.equal(server.users.has(email), false);
  });
}

test("locking while signing in again leaves the stored session and token exactly as they were", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const { controller, secrets } = await app(server, gate.backend);
  await controller.signUp("again@example.com", PASSWORD);
  server.expireSessions();
  await controller.sync();
  assert.equal(controller.view().sessionExpired, true);
  const stored = await secrets.get(SESSION_SECRET);
  const token = controller.api.token;
  gate.hold("pbkdf2");
  const again = controller.reauthenticate(PASSWORD);
  const held = await gate.next("pbkdf2");
  controller.lock();
  held.release();
  await again;
  assert.equal(controller.phase, "locked");
  assert.equal(controller.vault?.vaultKey, null);
  assert.equal(await secrets.get(SESSION_SECRET), stored);
  assert.equal(controller.api.token, token);
  assert.equal(controller.view().sessionExpired, true);
});

test("recording a fill during a pull keeps the remote password and never brings back a deleted login", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const time = clock();
  const email = "touch@example.com";
  const { controller } = await app(server, gate.backend, time);
  await controller.signUp(email, PASSWORD);
  const changed = (await controller.save("login", SITE("Bank", "old-pass")))!;
  const gone = (await controller.save("login", SITE("Retired", "gone-pass")))!;
  const other = await device(server, email, false, time);
  await syncNow(other.vault, other.api);
  time.advance(1000);
  await other.vault.save("login", { ...(other.vault.items.get(changed.id)!.data as Login), password: "new-remote" }, changed.id);
  await other.vault.remove(gone.id);
  await syncNow(other.vault, other.api);
  time.advance(1000);
  gate.hold("open");
  const syncing = controller.sync();
  const held = await gate.next("open");
  const touching = Promise.all([controller.markUsed(changed.id), controller.markUsed(gone.id)]);
  held.release();
  await Promise.all([syncing, touching]);
  await controller.sync();
  const kept = controller.item(changed.id)?.data as Login;
  assert.equal(kept.password, "new-remote");
  assert.equal(kept.lastUsedAt, time.now());
  assert.equal(controller.item(gone.id), null);
  assert.equal(server.user(email).items.get(gone.id)?.deleted, true);
  await syncNow(other.vault, other.api);
  assert.equal((other.vault.items.get(changed.id)?.data as Login).password, "new-remote");
  assert.equal(other.vault.items.has(gone.id), false);
});

for (const reader of ["list", "item", "view"] as const) {
  test(`an idle vault with a suspended companion locks the moment ${reader}() is called`, async () => {
    const server = new FakeServer();
    const { controller, clipboard, time } = await app(server);
    await controller.signUp(`${reader}-idle@example.com`, PASSWORD);
    const saved = (await controller.save("login", SITE("Bank", "secret-pass")))!;
    assert.ok(await controller.copy(saved.id, "password"));
    time.advance(CLIPBOARD_CLEAR_MS + 1);
    assert.equal(controller.list("").length, 1);
    await new Promise((done) => setImmediate(done));
    assert.equal(clipboard.state.text, "");
    assert.ok(await controller.copy(saved.id, "password"));
    time.advance(16 * 60 * 1000);
    if (reader === "list") assert.deepEqual(controller.list(""), []);
    if (reader === "item") assert.equal(controller.item(saved.id), null);
    if (reader === "view") assert.equal(controller.view().phase, "locked");
    assert.equal(controller.phase, "locked");
    assert.equal(controller.vault?.vaultKey, null);
    assert.equal(controller.vault?.items.size, 0);
    await new Promise((done) => setImmediate(done));
    assert.equal(clipboard.state.text, "");
  });
}
