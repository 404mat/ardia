import { test } from "node:test";
import assert from "node:assert/strict";

import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { LockedError, STATE_KEY } from "../src/vault.ts";
import type { LocalState } from "../src/vault.ts";
import { PASSWORD, device, gatedBackend, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

async function clashed(email: string) {
  const server = new FakeServer();
  const gate = gatedBackend();
  const time = clock();
  const a = await device(server, email, true, time, gate.backend);
  const item = await a.vault.save("login", login("Shape", "v1"));
  await syncNow(a.vault, a.api);
  time.advance(1000);
  await a.vault.save("login", login("Shape", "mine"), item.id);
  const user = server.user(email);
  user.items.set(item.id, { ...user.items.get(item.id)!, kind: "note" });
  return { server, gate, time, a, item, user };
}

for (const op of ["random", "seal"]) {
  test(`locking while a kind clash is copying the edit (${op}) keeps the queued edit for the next sync`, async () => {
    const { server, gate, time, a, item, user } = await clashed(`clash-${op}@example.com`);
    const queued = { ...a.vault.state.pending[item.id] };
    gate.hold(op);
    const syncing = syncNow(a.vault, a.api);
    const reply = await gate.next(op);
    a.vault.lock();
    reply.release();
    await assert.rejects(syncing, LockedError);
    assert.deepEqual(Object.keys(a.vault.state.pending), [item.id]);
    assert.deepEqual(a.vault.state.pending[item.id], queued);
    assert.deepEqual((a.storage.data.get(STATE_KEY) as LocalState).pending[item.id], queued);
    await a.vault.unlock(PASSWORD);
    const report = await syncNow(a.vault, a.api);
    const copy = report.resolutions.find((resolution) => resolution.kept === "copy");
    assert.ok(copy && copy.id !== item.id);
    assert.deepEqual(a.vault.state.pending, {});
    assert.equal(user.items.get(copy.id)?.kind, "login");
    const b = await device(server, `clash-${op}@example.com`, false, time);
    await syncNow(b.vault, b.api);
    assert.equal((b.vault.items.get(copy.id)?.data as Login).password, "mine");
  });
}

async function shared(email: string) {
  const server = new FakeServer();
  const gate = gatedBackend();
  const time = clock();
  const a = await device(server, email, true, time, gate.backend);
  const b = await device(server, email, false, time);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  for (const password of ["v2", "v3"]) {
    time.advance(1000);
    await a.vault.save("login", login("Bank", password), item.id);
    await syncNow(a.vault, a.api);
  }
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.state.envelopes[item.id].version, 3);
  time.advance(1000);
  await a.vault.save("login", login("Bank", "v4"), item.id);
  server.user(email).items.delete(item.id);
  return { server, gate, a, b, item };
}

test("an item the server lost comes back under a fresh id while this device keeps its last trusted copy", async () => {
  const { server, a, b, item } = await shared("lost-fresh@example.com");
  const report = await syncNow(a.vault, a.api);
  const copy = report.resolutions.find((resolution) => resolution.kept === "copy");
  assert.ok(copy && copy.id !== item.id);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(a.vault.state.envelopes[item.id].version, 3);
  assert.equal((a.vault.items.get(item.id)?.data as Login).password, "v3");
  assert.equal((a.vault.items.get(copy.id)?.data as Login).password, "v4");
  const stored = server.user("lost-fresh@example.com").items;
  assert.equal(stored.get(copy.id)?.version, 1);
  assert.equal(stored.has(item.id), false);
  const before = b.vault.state.cursor;
  const pulled = await syncNow(b.vault, b.api);
  assert.equal(pulled.pulled, 1);
  assert.ok(b.vault.state.cursor > before);
  assert.equal((b.vault.items.get(copy.id)?.data as Login).password, "v4");
  assert.equal(b.vault.state.envelopes[item.id].version, 3);
  await syncNow(b.vault, b.api);
  await syncNow(a.vault, a.api);
});

test("locking while a lost item is being recreated keeps the queued edit for the next sync", async () => {
  const { server, gate, a, b, item } = await shared("lost-lock@example.com");
  const queued = { ...a.vault.state.pending[item.id] };
  gate.hold("seal");
  const syncing = syncNow(a.vault, a.api);
  const reply = await gate.next("seal");
  a.vault.lock();
  reply.release();
  await assert.rejects(syncing, LockedError);
  assert.deepEqual(a.vault.state.pending, { [item.id]: queued });
  assert.equal(a.vault.state.envelopes[item.id].version, 3);
  await a.vault.unlock(PASSWORD);
  const report = await syncNow(a.vault, a.api);
  const copy = report.resolutions.find((resolution) => resolution.kept === "copy");
  assert.ok(copy);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(server.user("lost-lock@example.com").items.get(copy.id)?.version, 1);
  await syncNow(b.vault, b.api);
  assert.equal((b.vault.items.get(copy.id)?.data as Login).password, "v4");
});
