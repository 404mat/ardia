import { test } from "node:test";
import assert from "node:assert/strict";

import { VaultApi } from "../src/api.ts";
import { AuthClient, SESSION_SECRET } from "../src/auth.ts";
import { fromBase64, toBase64Url } from "../src/bytes.ts";
import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { RollbackError, STATE_KEY } from "../src/vault.ts";
import { PASSWORD, SERVER, device, login } from "./devices.ts";
import { FakeServer, SERVER_MAX_RESPONSE } from "./fakeServer.ts";
import { backend, clock, fromFetch } from "./helpers.ts";

test("two devices converge through delta pulls, and the server only ever holds ciphertext", async () => {
  const server = new FakeServer();
  const a = await device(server, "a@example.com", true);
  const saved = await a.vault.save("login", login("GitHub", "s3cret-pass"));
  await a.vault.save("note", { title: "Wi-Fi", body: "router-pass-123" });
  const report = await syncNow(a.vault, a.api);
  assert.equal(report.pushed, 2);
  assert.deepEqual(a.vault.state.pending, {});
  const b = await device(server, "a@example.com", false);
  await syncNow(b.vault, b.api);
  assert.equal((b.vault.items.get(saved.id)?.data as Login).password, "s3cret-pass");
  assert.equal(b.vault.list().length, 2);
  const wire = JSON.stringify(server.seen) + JSON.stringify([...server.user("a@example.com").items.values()]);
  for (const secret of ["s3cret-pass", "router-pass-123", "GitHub", "Wi-Fi", PASSWORD]) assert.ok(!wire.includes(secret), secret);
});

test("a vault larger than one response pulls across byte-capped pages without skipping or repeating an item", async () => {
  const server = new FakeServer();
  const a = await device(server, "big@example.com", true);
  const body = "x".repeat(32 * 1024);
  const saved = new Set<string>();
  for (let n = 0; n < 80; n++) saved.add((await a.vault.save("note", { title: `Note ${n}`, body })).id);
  assert.equal((await syncNow(a.vault, a.api)).pushed, 80);
  assert.equal(new Set(server.pulledIds).size, server.pulledIds.length);
  server.pulledIds.length = 0;
  server.pageBytes.length = 0;
  const b = await device(server, "big@example.com", false);
  const report = await syncNow(b.vault, b.api);
  assert.equal(report.pulled, 80);
  assert.ok(server.pageBytes.length >= 2, `expected several pages, got ${server.pageBytes.length}`);
  for (const bytes of server.pageBytes) assert.ok(bytes < SERVER_MAX_RESPONSE, `a page of ${bytes} bytes broke the budget`);
  assert.equal(server.pulledIds.length, 80);
  assert.deepEqual(new Set(server.pulledIds), saved);
  assert.deepEqual(new Set(b.vault.list().map((item) => item.id)), saved);
  assert.equal(b.vault.state.cursor, Math.max(...[...server.user("big@example.com").items.values()].map((item) => item.revision)));
});

test("edits made offline wait in the queue and push when the server is back", async () => {
  const server = new FakeServer();
  const a = await device(server, "q@example.com", true);
  server.offline = true;
  const item = await a.vault.save("login", login("Offline", "first"));
  await assert.rejects(syncNow(a.vault, a.api), /couldn't be reached/);
  assert.equal(Object.keys(a.vault.state.pending).length, 1);
  const stored = (await a.storage.get(STATE_KEY)) as { pending: Record<string, { data: string }> };
  assert.ok(!JSON.stringify(stored).includes("first"));
  server.offline = false;
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(server.user("q@example.com").items.get(item.id)?.version, 1);
});

test("a conflicting edit keeps the newer change on both devices", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "c@example.com", true, time);
  const item = await a.vault.save("login", login("Shared", "v1"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "c@example.com", false, time);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await a.vault.save("login", { ...login("Shared", "from-a"), urls: ["https://github.com"] }, item.id);
  time.advance(1000);
  await b.vault.save("login", login("Shared", "from-b"), item.id);
  await syncNow(a.vault, a.api);
  const bReport = await syncNow(b.vault, b.api);
  assert.deepEqual(bReport.resolutions, [{ id: item.id, kept: "local" }]);
  const aReport = await syncNow(a.vault, a.api);
  assert.equal(aReport.pulled, 1);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "from-b");
  assert.equal((b.vault.items.get(item.id)?.data as Login).password, "from-b");
  assert.equal(server.user("c@example.com").items.get(item.id)?.version, 3);
});

test("an older local edit loses to a newer remote one and is dropped", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "o@example.com", true, time);
  const item = await a.vault.save("login", login("Shared", "v1"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "o@example.com", false, time);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await b.vault.save("login", login("Shared", "older"), item.id);
  time.advance(1000);
  await a.vault.save("login", login("Shared", "newer"), item.id);
  await syncNow(a.vault, a.api);
  const report = await syncNow(b.vault, b.api);
  assert.deepEqual(report.resolutions, [{ id: item.id, kept: "remote" }]);
  assert.equal((b.vault.items.get(item.id)?.data as Login).password, "newer");
  assert.deepEqual(b.vault.state.pending, {});
});

test("deletes travel as sealed tombstones and a never-synced item disappears without reaching the server", async () => {
  const server = new FakeServer();
  const a = await device(server, "t@example.com", true);
  const item = await a.vault.save("login", login("Doomed", "x"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "t@example.com", false);
  await syncNow(b.vault, b.api);
  await a.vault.remove(item.id);
  await syncNow(a.vault, a.api);
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.items.has(item.id), false);
  assert.equal(b.vault.state.envelopes[item.id].deleted, true);
  const tombstone = server.user("t@example.com").items.get(item.id)!;
  assert.equal(typeof tombstone.data, "string");
  assert.ok(tombstone.data.length >= 40);
  const draft = await a.vault.save("note", { title: "Draft", body: "" });
  await a.vault.remove(draft.id);
  assert.equal(a.vault.items.has(draft.id), false);
  assert.equal(a.vault.state.pending[draft.id].deleted, true);
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(server.user("t@example.com").items.has(draft.id), false);
  assert.equal(a.vault.items.has(draft.id), false);
});

test("a server replaying an older copy of an item is caught as a rollback", async () => {
  const server = new FakeServer();
  const a = await device(server, "r@example.com", true);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  const old = { ...server.user("r@example.com").items.get(item.id)! };
  await a.vault.save("login", login("Bank", "v2"), item.id);
  await syncNow(a.vault, a.api);
  const user = server.user("r@example.com");
  user.cursor += 1;
  user.items.set(item.id, { ...old, revision: user.cursor });
  await assert.rejects(syncNow(a.vault, a.api), RollbackError);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "v2");
});

test("a tampered envelope is set aside as damaged without breaking the rest of the vault", async () => {
  const server = new FakeServer();
  const a = await device(server, "d@example.com", true);
  const good = await a.vault.save("login", login("Good", "fine"));
  const bad = await a.vault.save("login", login("Bad", "evil"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "d@example.com", false);
  const user = server.user("d@example.com");
  const raw = fromBase64(user.items.get(bad.id)!.data!);
  raw[raw.length - 1] ^= 1;
  user.items.set(bad.id, { ...user.items.get(bad.id)!, data: toBase64Url(raw) });
  await syncNow(b.vault, b.api);
  assert.ok(b.vault.items.has(good.id));
  assert.ok(!b.vault.items.has(bad.id));
  assert.deepEqual([...b.vault.damaged], [bad.id]);
});

test("locking wipes the vault key and plaintext, and unlock needs the master password", async () => {
  const server = new FakeServer();
  const a = await device(server, "l@example.com", true);
  const item = await a.vault.save("login", login("Locked", "hidden"));
  const key = a.vault.vaultKey!;
  a.vault.lock();
  assert.equal(a.vault.unlocked, false);
  assert.ok(key.every((byte) => byte === 0));
  assert.equal(a.vault.items.size, 0);
  await assert.rejects(a.vault.save("login", login("x", "y")), /locked/);
  await assert.rejects(a.vault.unlock("wrong password here"), /master password is wrong/);
  await a.vault.unlock(PASSWORD);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "hidden");
});

test("the session token lives in secrets, sign-in errors are friendly, and sign-out forgets it", async () => {
  const server = new FakeServer();
  const a = await device(server, "s@example.com", true);
  const stored = JSON.parse((await a.secrets.get(SESSION_SECRET))!);
  assert.equal(stored.server, SERVER);
  assert.ok(stored.token.startsWith("token-"));
  assert.ok(!JSON.stringify([...a.storage.data.values()]).includes(stored.token));
  const fresh = new AuthClient(new VaultApi(SERVER, fromFetch(server.fetch)), backend, a.secrets);
  assert.equal((await fresh.restore())?.userId, stored.userId);
  assert.equal((await fresh.refresh())?.email, "s@example.com");
  const elsewhere = new AuthClient(new VaultApi("https://other.test", fromFetch(server.fetch)), backend, a.secrets);
  assert.equal(await elsewhere.restore(), null);
  await assert.rejects(fresh.signIn("s@example.com", "not the password"), /email or master password is wrong/);
  await assert.rejects(fresh.signUp("bad-email", PASSWORD), /valid email/);
  await assert.rejects(fresh.signUp("n@example.com", "short"), /at least 12/);
  await a.auth.signOut();
  assert.equal(await a.secrets.get(SESSION_SECRET), null);
  assert.equal(server.sessions.size, 0);
  const sent = server.seen.find((entry) => entry.path === "/api/auth/sign-in/email");
  assert.ok(sent && !sent.body.includes(PASSWORD));
  assert.throws(() => new VaultApi("http://vault.example.com", fromFetch(server.fetch)), /https/);
  assert.equal(new VaultApi("http://localhost:3000/", fromFetch(server.fetch)).server, "http://localhost:3000");
});
