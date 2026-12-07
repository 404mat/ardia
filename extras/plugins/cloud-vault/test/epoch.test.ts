import { test } from "node:test";
import assert from "node:assert/strict";

import { SESSION_SECRET } from "../src/auth.ts";
import { AutofillBroker } from "../src/autofill.ts";
import type { CryptoBackend } from "../src/backend.ts";
import { Controller } from "../src/controller.ts";
import { normalizePayload } from "../src/items.ts";
import type { VaultItem } from "../src/items.ts";
import { gatedBackend, holdReply } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const PASSWORD = "correct horse battery staple";
const PAGE = "https://github.com/login";
const SENDER = { url: PAGE, frameId: 0, tabActive: true, document: "doc-0123456789abcdef" };
const GITHUB = { title: "GitHub", username: "octo", password: "gh-pass", urls: ["https://github.com"], totp: "JBSWY3DPEHPK3PXP" };

function app(server: FakeServer, crypto: CryptoBackend = backend) {
  const clipboard = memoryClipboard();
  const active = { url: PAGE as string | null };
  const secrets = memorySecrets();
  const controller = new Controller({ http: fromFetch(server.fetch), backend: crypto, secrets, storage: memoryStorage(), clipboard, activeUrl: () => active.url, now: clock().now });
  return { controller, clipboard, active, secrets };
}

async function signedUp(server: FakeServer, email: string, crypto: CryptoBackend = backend) {
  const parts = app(server, crypto);
  await parts.controller.start();
  await parts.controller.configure("https://vault.test");
  await parts.controller.signUp(email, PASSWORD);
  assert.equal(parts.controller.error, null);
  return parts;
}

test("a fill whose code is still being made is refused if the vault locks or the tab moves meanwhile", async () => {
  const item: VaultItem = { id: "gh", kind: "login", version: 1, revision: 1, data: normalizePayload("login", GITHUB, 1) };
  const state = { epoch: 0, unlocked: true, url: PAGE as string | null };
  let finish: (code: string) => void = () => {};
  const broker = new AutofillBroker({
    unlocked: () => state.unlocked,
    activeUrl: () => state.url,
    logins: () => [item],
    totp: () => new Promise<string>((done) => (finish = done)),
    markUsed: async () => {},
    epoch: () => state.epoch,
    now: () => 1,
  });
  const locked = broker.fill(SENDER, "gh");
  state.epoch++;
  state.unlocked = false;
  finish("123456");
  assert.deepEqual(await locked, { ok: false, reason: "Cloud Vault locked before the fill finished" });
  state.unlocked = true;
  const moved = broker.fill(SENDER, "gh");
  state.url = "https://evil.example/";
  finish("123456");
  assert.equal((await moved).ok, false);
  state.url = PAGE;
  const fine = broker.fill(SENDER, "gh");
  finish("654321");
  assert.deepEqual(await fine, { ok: true, username: "octo", password: "gh-pass", totp: "654321", document: SENDER.document });
});

test("locking while a verification code is computed keeps it off the clipboard", async () => {
  const gate = gatedBackend();
  const { controller, clipboard } = await signedUp(new FakeServer(), "totp@example.com", gate.backend);
  const saved = (await controller.save("login", GITHUB))!;
  clipboard.state.text = "before";
  gate.hold("hmac");
  const copying = controller.copy(saved.id, "totp");
  const held = await gate.next("hmac");
  controller.lock();
  held.release();
  assert.equal(await copying, false);
  assert.equal(clipboard.state.text, "before");
});

test("locking while signing in again keeps the vault locked", async () => {
  const gate = gatedBackend();
  const server = new FakeServer();
  const { controller } = await signedUp(server, "reauth@example.com", gate.backend);
  server.expireSessions();
  await controller.sync();
  assert.equal(controller.view().sessionExpired, true);
  gate.hold("pbkdf2");
  const again = controller.reauthenticate(PASSWORD);
  const held = await gate.next("pbkdf2");
  controller.lock();
  held.release();
  await again;
  assert.equal(controller.phase, "locked");
  assert.equal(controller.vault?.vaultKey, null);
});

test("locking while a sign-in is fetching the vault key leaves the vault signed out", async () => {
  const server = new FakeServer();
  const first = await signedUp(server, "midway@example.com");
  await first.controller.signOut();
  const { controller } = app(server);
  await controller.start();
  await controller.configure("https://vault.test");
  const gate = holdReply(server, "/api/v1/vault/key");
  const signing = controller.signIn("midway@example.com", PASSWORD);
  await gate.arrived;
  controller.lock();
  gate.release();
  await signing;
  assert.notEqual(controller.phase, "unlocked");
  assert.equal(controller.vault, null);
});

test("overlapping syncs run one at a time and a late request still gets its own pass", async () => {
  const server = new FakeServer();
  const { controller } = await signedUp(server, "single@example.com");
  server.peakInflight = 0;
  const syncs = server.seen.length;
  await Promise.all([controller.syncQuietly(), controller.syncQuietly(), controller.save("login", GITHUB), controller.syncQuietly()]);
  assert.equal(server.peakInflight, 1);
  assert.equal(controller.view().pending, 0);
  assert.ok(server.seen.length > syncs);
});

test("two sign-ins started together finish one after the other, each with its own account's key", async () => {
  const server = new FakeServer();
  for (const email of ["alice@example.com", "bob@example.com"]) {
    const made = await signedUp(server, email);
    await made.controller.save("note", { title: `${email} note`, body: "x" });
    await made.controller.signOut();
  }
  const { controller, secrets } = app(server);
  await controller.start();
  await controller.configure("https://vault.test");
  const gate = holdReply(server, "/api/v1/vault/key");
  const alice = controller.signIn("alice@example.com", PASSWORD);
  await gate.arrived;
  const bob = controller.signIn("bob@example.com", PASSWORD);
  await Promise.race([bob, new Promise((done) => setTimeout(done, 1500))]);
  gate.release();
  await Promise.all([alice, bob]);
  assert.equal(controller.error, null);
  assert.equal(JSON.parse((await secrets.get(SESSION_SECRET))!).userId, controller.vault?.state.userId);
  assert.equal(controller.phase, "unlocked");
  assert.equal(controller.vault?.state.userId, server.user("bob@example.com").id);
  assert.equal(controller.vault?.state.key?.wrappedKey, server.user("bob@example.com").key?.wrappedKey);
  assert.deepEqual(controller.list("").map((summary) => summary.title), ["bob@example.com note"]);
});
