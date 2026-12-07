import { test } from "node:test";
import assert from "node:assert/strict";

import { CLIPBOARD_CLEAR_MS, Controller, SETTINGS_KEY } from "../src/controller.ts";
import { SESSION_SECRET } from "../src/auth.ts";
import type { Login } from "../src/items.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "./helpers.ts";

const PASSWORD = "correct horse battery staple";

type Shared = { secrets: ReturnType<typeof memorySecrets>; storage: ReturnType<typeof memoryStorage> };

function app(server: FakeServer, shared?: Shared, fetch: (request: Request) => Promise<Response> = server.fetch) {
  const time = clock();
  const clipboard = memoryClipboard();
  const secrets = shared?.secrets ?? memorySecrets();
  const storage = shared?.storage ?? memoryStorage();
  const active = { url: "https://github.com/login" as string | null };
  const controller = new Controller({ http: fromFetch(fetch), backend, secrets, storage, clipboard, activeUrl: () => active.url, now: time.now });
  return { controller, time, clipboard, secrets, storage, active };
}

async function ready(server: FakeServer) {
  const parts = app(server);
  await parts.controller.start();
  await parts.controller.configure("https://vault.test");
  await parts.controller.signUp("me@example.com", PASSWORD);
  assert.equal(parts.controller.error, null);
  return parts;
}

test("sign up creates the vault, then save, search, copy and fill work end to end", async () => {
  const server = new FakeServer();
  const { controller, clipboard, time } = await ready(server);
  assert.equal(controller.phase, "unlocked");
  const saved = await controller.save("login", { title: "GitHub", username: "octo", password: "gh-pass", urls: ["https://github.com"], totp: "JBSWY3DPEHPK3PXP" });
  assert.ok(saved);
  assert.equal(controller.view().pending, 0);
  assert.deepEqual(
    controller.list("git").map((summary) => summary.title),
    ["GitHub"],
  );
  assert.equal(controller.bestFor("https://github.com/session")?.id, saved.id);
  assert.equal(controller.bestFor("https://gitlab.com"), null);
  assert.ok(await controller.copy(saved.id, "password"));
  assert.equal(clipboard.state.text, "gh-pass");
  assert.match(controller.view().notice ?? "", /clears in 30 seconds/);
  assert.ok(await controller.copy(saved.id, "totp"));
  assert.match(clipboard.state.text ?? "", /^\d{6}$/);
  time.advance(CLIPBOARD_CLEAR_MS + 1);
  await controller.tick();
  assert.equal(clipboard.state.text, "");
  assert.equal(controller.view().notice, null);
  const fill = await controller.broker.fill({ url: "https://github.com/login", frameId: 0, tabActive: true, document: "doc-0123456789abcdef" }, saved.id);
  assert.equal(fill.ok && fill.password, "gh-pass");
  assert.ok(((controller.item(saved.id)?.data as Login).lastUsedAt ?? 0) > 0);
});

test("the clipboard is left alone when something else was copied over it", async () => {
  const server = new FakeServer();
  const { controller, clipboard, time } = await ready(server);
  const saved = await controller.save("login", { title: "Mail", username: "me", password: "mail-pass", urls: ["https://mail.example"] });
  await controller.copy(saved!.id, "password");
  clipboard.state.text = "something the user copied";
  time.advance(CLIPBOARD_CLEAR_MS + 1);
  await controller.tick();
  assert.equal(clipboard.state.text, "something the user copied");
});

test("idle time locks the vault, wipes captures, and unlocking needs the master password", async () => {
  const server = new FakeServer();
  const { controller, time } = await ready(server);
  controller.broker.capture({ url: "https://github.com/login", frameId: 0, tabActive: true, document: "doc-0123456789abcdef" }, "octo", "captured-pass");
  assert.equal(controller.view().captures.length, 1);
  time.advance(16 * 60 * 1000);
  await controller.tick();
  assert.equal(controller.phase, "locked");
  assert.equal(controller.view().captures.length, 0);
  assert.deepEqual(controller.list(""), []);
  await controller.unlock("wrong master password");
  assert.equal(controller.phase, "locked");
  assert.match(controller.error ?? "", /wrong/);
  await controller.unlock(PASSWORD);
  assert.equal(controller.phase, "unlocked");
});

test("a restart restores the session from secrets but starts locked", async () => {
  const server = new FakeServer();
  const first = await ready(server);
  await first.controller.save("note", { title: "Kept", body: "across restarts" });
  const second = app(server, { secrets: first.secrets, storage: first.storage });
  await second.controller.start();
  assert.equal(second.controller.phase, "locked");
  assert.equal(second.controller.view().email, "me@example.com");
  await second.controller.unlock(PASSWORD);
  assert.deepEqual(
    second.controller.list("").map((summary) => summary.title),
    ["Kept"],
  );
  const settings = (await first.storage.get(SETTINGS_KEY)) as { server: string };
  assert.equal(settings.server, "https://vault.test");
});

test("a second device signs in, adopts the vault key and sees the same items", async () => {
  const server = new FakeServer();
  const first = await ready(server);
  await first.controller.save("card", { title: "Visa", number: "4111111111111111", expiry: "12/29", code: "123" });
  const second = app(server);
  await second.controller.start();
  await second.controller.configure("https://vault.test");
  await second.controller.signIn("ME@example.com", PASSWORD);
  assert.equal(second.controller.error, null);
  const [card] = second.controller.list("visa");
  assert.equal(card.subtitle, "•••• 1111");
  assert.ok(await second.controller.copy(card.id, "number"));
  assert.equal(second.clipboard.state.text, "4111111111111111");
  assert.deepEqual(await second.controller.devices(), [{ id: "d1", createdAt: "", expiresAt: "", userAgent: null, current: true }]);
});

test("captured logins save as new items or update the matching one", async () => {
  const server = new FakeServer();
  const { controller } = await ready(server);
  const existing = await controller.save("login", { title: "GitHub", username: "octo", password: "old", urls: ["https://github.com"] });
  const sender = { url: "https://github.com/session", frameId: 0, tabActive: true };
  controller.broker.capture(sender, "octo", "new-pass");
  controller.broker.capture(sender, "second", "other-pass");
  const updated = await controller.saveCapture("https://github.com", "octo");
  assert.equal(updated?.id, existing?.id);
  assert.equal((controller.item(existing!.id)?.data as Login).password, "new-pass");
  const created = await controller.saveCapture("https://github.com", "second");
  assert.deepEqual((created?.data as Login).urls, ["https://github.com"]);
  assert.equal(created?.data.title, "github.com");
  await controller.saveCapture("https://github.com", "second");
  assert.match(controller.error ?? "", /no longer waiting/);
});

test("signing out clears local state and the stored session, and the server must be https", async () => {
  const server = new FakeServer();
  const { controller, secrets, storage } = await ready(server);
  await controller.configure("https://elsewhere.test");
  assert.match(controller.error ?? "", /sign out before/);
  await controller.signOut();
  assert.equal(controller.phase, "signedOut");
  assert.equal(secrets.data.size, 0);
  assert.equal(await storage.get("vault"), null);
  await controller.configure("http://vault.example.com");
  assert.match(controller.error ?? "", /https/);
  await controller.configure("http://localhost:3000");
  assert.equal(controller.error, null);
  assert.equal(controller.view().server, "http://localhost:3000");
});

test("generated passwords come from the crypto engine and respect options", async () => {
  const server = new FakeServer();
  const { controller } = await ready(server);
  const generated = await controller.generate({ length: 24, symbols: false });
  assert.equal(generated.length, 24);
  assert.match(generated, /^[A-Za-z0-9]+$/);
});

test("filling a login never outranks a real edit made on another device", async () => {
  const server = new FakeServer();
  const first = await ready(server);
  const saved = await first.controller.save("login", { title: "GitHub", username: "octo", password: "old-pass", urls: ["https://github.com"] });
  const second = app(server);
  await second.controller.start();
  await second.controller.configure("https://vault.test");
  await second.controller.signIn("me@example.com", PASSWORD);
  second.time.advance(60_000);
  const login = second.controller.item(saved!.id)?.data as Login;
  await second.controller.vault!.save("login", { ...login, password: "new-pass" }, saved!.id);
  first.time.advance(120_000);
  const fill = await first.controller.broker.fill({ url: "https://github.com/login", frameId: 0, tabActive: true, document: "doc-0123456789abcdef" }, saved!.id);
  assert.equal(fill.ok, true);
  const used = first.controller.item(saved!.id)?.data as Login;
  assert.equal(used.updatedAt, login.updatedAt);
  assert.ok((used.lastUsedAt ?? 0) > login.updatedAt);
  await first.controller.sync();
  await second.controller.sync();
  assert.equal((second.controller.item(saved!.id)?.data as Login).password, "new-pass");
  await first.controller.sync();
  assert.equal((first.controller.item(saved!.id)?.data as Login).password, "new-pass");
});

test("an idle vault refuses to fill and locks itself even when the companion stops ticking", async () => {
  const server = new FakeServer();
  const { controller, time } = await ready(server);
  const saved = await controller.save("login", { title: "GitHub", username: "octo", password: "gh-pass", urls: ["https://github.com"] });
  time.advance(16 * 60 * 1000);
  const sender = { url: "https://github.com/login", frameId: 0, tabActive: true, document: "doc-0123456789abcdef" };
  assert.deepEqual(await controller.broker.fill(sender, saved!.id), { ok: false, reason: "Cloud Vault is locked" });
  assert.equal(controller.phase, "locked");
  assert.equal(controller.vault?.vaultKey, null);
});

test("a device keeps the key settings it proved with the master password, not what the key endpoint claims", async () => {
  const server = new FakeServer();
  await ready(server);
  const tampering = async (request: Request): Promise<Response> => {
    const response = await server.fetch(request);
    if (request.method !== "GET" || new URL(request.url).pathname !== "/api/v1/vault/key" || response.status !== 200) return response;
    const body = (await response.json()) as { kdf: { iterations: number } };
    return new Response(JSON.stringify({ ...body, kdf: { ...body.kdf, iterations: 700_000 } }), { status: 200, headers: { "content-type": "application/json" } });
  };
  const second = app(server, undefined, tampering);
  await second.controller.start();
  await second.controller.configure("https://vault.test");
  await second.controller.signIn("me@example.com", PASSWORD);
  assert.equal(second.controller.error, null);
  assert.equal(second.controller.vault?.state.key?.kdf.iterations, 600_000);
  second.controller.lock();
  await second.controller.unlock(PASSWORD);
  assert.equal(second.controller.phase, "unlocked");
});

test("an expired session asks to sign in again and keeps every unsynced edit until it does", async () => {
  const server = new FakeServer();
  const { controller, storage } = await ready(server);
  const kept = await controller.save("login", { title: "GitHub", username: "octo", password: "v1", urls: ["https://github.com"] });
  server.expireSessions();
  const offline = await controller.save("note", { title: "While expired", body: "queued" });
  await controller.save("login", { ...(controller.item(kept!.id)!.data as Login), password: "v2" }, kept!.id);
  assert.equal(controller.view().sessionExpired, true);
  assert.equal(controller.view().error, null);
  assert.equal(controller.view().pending, 2);
  assert.equal(controller.phase, "unlocked");
  await controller.reauthenticate("not the master password");
  assert.match(controller.error ?? "", /wrong/);
  assert.equal(controller.view().sessionExpired, true);
  assert.equal(controller.view().pending, 2);
  controller.lock();
  await controller.reauthenticate(PASSWORD);
  assert.equal(controller.error, null);
  assert.equal(controller.phase, "unlocked");
  assert.equal(controller.view().sessionExpired, false);
  assert.equal(controller.view().pending, 0);
  const user = server.user("me@example.com");
  assert.equal(user.items.get(offline!.id)?.version, 1);
  assert.equal(user.items.get(kept!.id)?.version, 2);
  assert.ok(await storage.get("vault"));
  const other = app(server);
  await other.controller.start();
  await other.controller.configure("https://vault.test");
  await other.controller.signIn("me@example.com", PASSWORD);
  assert.equal((other.controller.item(kept!.id)?.data as Login).password, "v2");
  assert.equal(other.controller.item(offline!.id)?.data.title, "While expired");
});

test("signing in again refuses a different account and keeps this vault", async () => {
  const server = new FakeServer();
  const { controller, secrets } = await ready(server);
  const before = await secrets.get(SESSION_SECRET);
  await controller.save("note", { title: "Mine", body: "x" });
  const stranger = app(server);
  await stranger.controller.start();
  await stranger.controller.configure("https://vault.test");
  await stranger.controller.signUp("stranger@example.com", PASSWORD);
  server.expireSessions();
  await controller.sync();
  assert.equal(controller.view().sessionExpired, true);
  controller.settings.email = "stranger@example.com";
  await controller.reauthenticate(PASSWORD);
  assert.match(controller.error ?? "", /different account/);
  assert.equal(await secrets.get(SESSION_SECRET), before);
  assert.equal(controller.view().sessionExpired, true);
  assert.deepEqual(
    controller.list("").map((summary) => summary.title),
    ["Mine"],
  );
});
