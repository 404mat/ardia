import { test } from "node:test";
import assert from "node:assert/strict";

import { fromBase64, toBase64Url } from "../src/bytes.ts";
import type { Login, Note } from "../src/items.ts";
import { MAX_BATCH_BYTES, apply, batches, syncNow } from "../src/sync.ts";
import type { Resolution } from "../src/sync.ts";
import { device, login } from "./devices.ts";
import { FakeServer, SERVER_MAX_BATCH, SERVER_MAX_BODY } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

const FUTURE = "2099-01-01T00:00:00.000Z";

function tamper(data: string): string {
  const raw = fromBase64(data);
  raw[raw.length - 1] ^= 1;
  return toBase64Url(raw);
}

test("a large offline queue drains in batches the server accepts", async () => {
  const server = new FakeServer();
  const a = await device(server, "bulk@example.com", true);
  server.offline = true;
  const ids: string[] = [];
  for (let n = 0; n < 160; n++) {
    const body = n % 2 === 0 ? `${n}:`.padEnd(30_000, "x") : `note ${n}`;
    ids.push((await a.vault.save("note", { title: `Note ${n}`, body })).id);
  }
  await assert.rejects(syncNow(a.vault, a.api), /couldn't be reached/);
  server.offline = false;
  const report = await syncNow(a.vault, a.api);
  assert.equal(report.pushed, 160);
  assert.deepEqual(a.vault.state.pending, {});
  assert.ok(server.batches.length >= 3);
  assert.ok(server.batches.every((size) => size >= 1 && size <= SERVER_MAX_BATCH));
  assert.equal(server.batches.reduce((sum, size) => sum + size, 0), 160);
  const stored = server.user("bulk@example.com").items;
  assert.ok(ids.every((id) => stored.get(id)?.version === 1));
  const b = await device(server, "bulk@example.com", false);
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.list().length, 160);
  assert.equal((b.vault.items.get(ids[4])?.data as Note).body.length, 30_000);
});

test("batches respect both the change count and the body size", () => {
  const big = (n: number) => ({ id: `item-${String(n).padStart(16, "0")}`, kind: "note", expectedVersion: 0, data: "A".repeat(90_000), deleted: false });
  const small = (n: number) => ({ ...big(n), data: "A".repeat(100) });
  const many = batches(Array.from({ length: 250 }, (_, n) => small(n)));
  assert.deepEqual(
    many.map((batch) => batch.length),
    [100, 100, 50],
  );
  const heavy = batches(Array.from({ length: 60 }, (_, n) => big(n)));
  assert.ok(heavy.length > 1);
  for (const batch of heavy) assert.ok(JSON.stringify({ since: 0, changes: batch }).length < Math.min(MAX_BATCH_BYTES + 1024, SERVER_MAX_BODY));
});

test("a forged newer copy with bad ciphertext and a future time can't erase a local edit or the saved item", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "forged@example.com", true, time);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  time.advance(1000);
  await a.vault.save("login", login("Bank", "local-edit"), item.id);
  const user = server.user("forged@example.com");
  const good = user.items.get(item.id)!;
  user.cursor += 1;
  user.items.set(item.id, { ...good, version: 7, revision: user.cursor, data: tamper(good.data!), updatedAt: FUTURE });
  const report = await syncNow(a.vault, a.api);
  assert.deepEqual(report.resolutions, [{ id: item.id, kept: "local" }]);
  assert.equal(report.rejected, 1);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "local-edit");
  assert.equal(a.vault.damaged.size, 0);
  assert.equal(user.items.get(item.id)?.version, 8);
  assert.deepEqual(a.vault.state.pending, {});
  const b = await device(server, "forged@example.com", false, time);
  await syncNow(b.vault, b.api);
  assert.equal((b.vault.items.get(item.id)?.data as Login).password, "local-edit");
});

test("a forged reply keeps an unsynced edit queued and the trusted copy untouched", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "queued@example.com", true, time);
  const item = await a.vault.save("login", login("Mail", "v1"));
  await syncNow(a.vault, a.api);
  const trusted = { ...a.vault.state.envelopes[item.id] };
  time.advance(1000);
  await a.vault.save("login", login("Mail", "unsynced"), item.id);
  const user = server.user("queued@example.com");
  user.cursor += 1;
  user.items.set(item.id, { ...trusted, version: 9, revision: user.cursor, data: tamper(trusted.data!), updatedAt: FUTURE });
  const page = await a.api.pull(a.vault.state.cursor, 200);
  const resolutions: Resolution[] = [];
  await a.vault.transact((txn) => apply(a.vault, txn, page.items, resolutions));
  assert.deepEqual(resolutions, [{ id: item.id, kept: "local" }]);
  assert.deepEqual(a.vault.state.envelopes[item.id], trusted);
  assert.equal(a.vault.state.pending[item.id].baseVersion, 9);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "unsynced");
});

test("a remote tombstone dated in the future never deletes a newer local edit", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "tomb@example.com", true, time);
  const item = await a.vault.save("login", login("Keep", "v1"));
  await syncNow(a.vault, a.api);
  time.advance(1000);
  await a.vault.save("login", login("Keep", "still-here"), item.id);
  const user = server.user("tomb@example.com");
  user.cursor += 1;
  user.items.set(item.id, { ...user.items.get(item.id)!, version: 2, revision: user.cursor, deleted: true, data: "", updatedAt: FUTURE });
  await syncNow(a.vault, a.api);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "still-here");
  assert.equal(user.items.get(item.id)?.deleted, false);
  assert.equal(user.items.get(item.id)?.version, 3);
});

test("an item the server lost is created again instead of wedging every later sync", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "lost@example.com", true, time);
  const item = await a.vault.save("login", login("Lost", "v1"));
  await syncNow(a.vault, a.api);
  time.advance(1000);
  await a.vault.save("login", login("Lost", "v2"), item.id);
  const gone = await a.vault.save("note", { title: "Gone", body: "x" });
  await syncNow(a.vault, a.api);
  await a.vault.remove(gone.id);
  time.advance(1000);
  await a.vault.save("login", login("Lost", "v3"), item.id);
  server.user("lost@example.com").items.delete(item.id);
  server.user("lost@example.com").items.delete(gone.id);
  const report = await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  const copy = report.resolutions.find((resolution) => resolution.kept === "copy");
  assert.ok(copy && copy.id !== item.id);
  assert.equal(server.user("lost@example.com").items.get(copy.id)?.version, 1);
  assert.equal(server.user("lost@example.com").items.has(item.id), false);
  assert.equal(server.user("lost@example.com").items.has(gone.id), false);
  assert.equal((a.vault.items.get(copy.id)?.data as Login).password, "v3");
  await syncNow(a.vault, a.api);
  const b = await device(server, "lost@example.com", false, time);
  await syncNow(b.vault, b.api);
  assert.equal((b.vault.items.get(copy.id)?.data as Login).password, "v3");
});

test("an item whose kind changed on the server is kept as a copy instead of failing every sync", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "kind@example.com", true, time);
  const item = await a.vault.save("login", login("Shape", "v1"));
  await syncNow(a.vault, a.api);
  time.advance(1000);
  await a.vault.save("login", login("Shape", "mine"), item.id);
  const user = server.user("kind@example.com");
  user.items.set(item.id, { ...user.items.get(item.id)!, kind: "note" });
  const report = await syncNow(a.vault, a.api);
  const copy = report.resolutions.find((resolution) => resolution.kept === "copy");
  assert.ok(copy && copy.id !== item.id);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal((a.vault.items.get(copy.id)?.data as Login).password, "mine");
  assert.equal(user.items.get(copy.id)?.kind, "login");
  await syncNow(a.vault, a.api);
});
