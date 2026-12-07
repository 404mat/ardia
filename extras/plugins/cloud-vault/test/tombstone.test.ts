import { test } from "node:test";
import assert from "node:assert/strict";

import { fromBase64, toBase64Url } from "../src/bytes.ts";
import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { PASSWORD, device, holdReply, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend, clock } from "./helpers.ts";

async function synced(email: string) {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, email, true, time);
  const item = await a.vault.save("login", login("Bank", "trusted"));
  await syncNow(a.vault, a.api);
  return { server, time, a, item, user: server.user(email) };
}

function forge(user: ReturnType<FakeServer["user"]>, id: string, fields: { deleted: boolean; data: string; version?: number }) {
  const current = user.items.get(id)!;
  user.cursor += 1;
  user.items.set(id, { ...current, ...fields, version: fields.version ?? current.version + 1, revision: user.cursor });
}

test("a server can't forge a deletion: unauthenticated tombstones never erase a trusted item", async () => {
  const { a, item, user } = await synced("forge-tomb@example.com");
  const random = toBase64Url(Uint8Array.of(1, ...(await backend.random(300))));
  forge(user, item.id, { deleted: true, data: random });
  const report = await syncNow(a.vault, a.api);
  assert.equal(report.rejected, 1);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "trusted");
  assert.equal(a.vault.state.envelopes[item.id].deleted, false);
  assert.equal(a.vault.state.envelopes[item.id].version, 1);
});

test("flipping the deleted flag on real ciphertext is caught in both directions", async () => {
  const { a, item, user } = await synced("flip@example.com");
  const real = user.items.get(item.id)!;
  await assert.rejects(a.vault.open(real.id, real.kind, real.version, real.data, true), /whether an item is deleted/);
  await a.vault.remove(item.id);
  const tombstone = a.vault.state.pending[item.id];
  assert.equal(tombstone.deleted, true);
  assert.equal(await a.vault.open(item.id, "login", tombstone.version, tombstone.data, true), null);
  await assert.rejects(a.vault.open(item.id, "login", tombstone.version, tombstone.data, false), /whether an item is deleted/);
});

test("a genuine tombstone from another device is verified and removes the item", async () => {
  const { server, time, a, item } = await synced("genuine@example.com");
  const b = await device(server, "genuine@example.com", false, time);
  await syncNow(b.vault, b.api);
  await b.vault.remove(item.id);
  await syncNow(b.vault, b.api);
  const report = await syncNow(a.vault, a.api);
  assert.equal(report.rejected, 0);
  assert.equal(a.vault.items.has(item.id), false);
  assert.equal(a.vault.state.envelopes[item.id].deleted, true);
  const stored = server.user("genuine@example.com").items.get(item.id)!;
  assert.ok(fromBase64(stored.data).length > 29);
});

test("409 entries for ids outside the submitted batch are ignored", async () => {
  const { server, time, a, user } = await synced("scoped@example.com");
  const other = await a.vault.save("login", login("Other", "v1"));
  await syncNow(a.vault, a.api);
  for (let n = 0; n < 100; n++) await a.vault.save("note", { title: `Note ${n}`, body: "x" });
  time.advance(1000);
  await a.vault.save("login", login("Other", "queued-edit"), other.id);
  const original = server.apply.bind(server);
  let forged = false;
  server.apply = (owner, changes) => {
    if (forged || changes.some((change) => change.id === other.id)) return original(owner, changes);
    forged = true;
    const victim = { ...user.items.get(other.id)!, version: 40, deleted: true, data: toBase64Url(Uint8Array.of(1, ...new Uint8Array(64))) };
    return { ok: false as const, conflicts: [victim], missing: [other.id] };
  };
  const report = await syncNow(a.vault, a.api);
  assert.ok(forged);
  assert.deepEqual(report.resolutions, []);
  assert.equal(report.rejected, 0);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(a.vault.state.envelopes[other.id].version, 2);
  assert.equal((a.vault.items.get(other.id)?.data as Login).password, "queued-edit");
  assert.equal([...a.vault.items.values()].filter((entry) => entry.kind === "login" && (entry.data as Login).title === "Other").length, 1);
});

test("a delete the server reports missing stays deleted, keeps its version and is never counted as damaged", async () => {
  const { a, item, user } = await synced("missing@example.com");
  await a.vault.remove(item.id);
  user.items.delete(item.id);
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(a.vault.state.envelopes[item.id].version, 1);
  assert.equal(a.vault.state.envelopes[item.id].deleted, true);
  assert.equal(a.vault.items.has(item.id), false);
  a.vault.lock();
  await a.vault.unlock(PASSWORD);
  assert.equal(a.vault.items.has(item.id), false);
  assert.equal(a.vault.damaged.size, 0);
});

test("deleting a login while its first upload is in flight deletes it on the server instead of resurrecting it", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "inflight@example.com", true, time);
  const item = await a.vault.save("login", login("Fresh", "brand-new"));
  const gate = holdReply(server, "/api/v1/vault/sync");
  const syncing = syncNow(a.vault, a.api);
  await gate.arrived;
  await a.vault.remove(item.id);
  gate.release();
  await syncing;
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(a.vault.items.has(item.id), false);
  const stored = server.user("inflight@example.com").items.get(item.id)!;
  assert.equal(stored.deleted, true);
  assert.equal(stored.version, 2);
  const b = await device(server, "inflight@example.com", false, time);
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.items.has(item.id), false);
});
