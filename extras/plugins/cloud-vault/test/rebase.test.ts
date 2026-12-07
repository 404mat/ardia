import { test } from "node:test";
import assert from "node:assert/strict";

import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { LockedError, STATE_KEY } from "../src/vault.ts";
import type { LocalState } from "../src/vault.ts";
import { PASSWORD, device, gatedBackend, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

test("locking while a winning local edit is resealed keeps the acknowledged copy, so the edit still lands", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const time = clock();
  const a = await device(server, "rebase-lock@example.com", true, time, gate.backend);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "rebase-lock@example.com", false, time);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await b.vault.save("login", login("Bank", "from-b"), item.id);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await a.vault.save("login", login("Bank", "newer-on-a"), item.id);
  const queued = { ...a.vault.state.pending[item.id] };
  gate.hold("seal");
  const syncing = syncNow(a.vault, a.api);
  const held = await gate.next("seal");
  a.vault.lock();
  held.release();
  await assert.rejects(syncing, LockedError);
  assert.equal(a.vault.state.envelopes[item.id].version, 1);
  assert.deepEqual(a.vault.state.pending[item.id], queued);
  assert.equal((a.storage.data.get(STATE_KEY) as LocalState).envelopes[item.id].version, 1);
  await a.vault.unlock(PASSWORD);
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(server.user("rebase-lock@example.com").items.get(item.id)?.version, 3);
  await syncNow(b.vault, b.api);
  assert.equal((b.vault.items.get(item.id)?.data as Login).password, "newer-on-a");
});

test("an equal-version conflict on retry rebases instead of stranding the queue", async () => {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, "equal@example.com", true, time);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  const b = await device(server, "equal@example.com", false, time);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await b.vault.save("login", login("Bank", "from-b"), item.id);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  await a.vault.save("login", login("Bank", "newer-on-a"), item.id);
  const remote = server.user("equal@example.com").items.get(item.id)!;
  a.vault.state = { ...a.vault.state, envelopes: { ...a.vault.state.envelopes, [item.id]: { ...remote } }, cursor: remote.revision };
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal((server.user("equal@example.com").items.get(item.id)?.version), 3);
});

test("a 409 with truncated conflict bodies pulls the rest and settles every queued edit", async () => {
  const server = new FakeServer();
  const time = clock();
  const email = "truncated@example.com";
  const a = await device(server, email, true, time);
  const ids: string[] = [];
  for (let n = 0; n < 6; n++) ids.push((await a.vault.save("login", login(`Site ${n}`, "v1"))).id);
  await syncNow(a.vault, a.api);
  const b = await device(server, email, false, time);
  await syncNow(b.vault, b.api);
  time.advance(1000);
  for (const id of ids) await a.vault.save("login", login("Mine", "older-on-a"), id);
  time.advance(1000);
  for (const id of ids) await b.vault.save("login", login("Theirs", "newer-on-b"), id);
  server.conflictBudget = 1;
  server.beforeReply = async (path) => {
    if (path !== "/api/v1/vault/items") return;
    server.beforeReply = null;
    await syncNow(b.vault, b.api);
  };
  const report = await syncNow(a.vault, a.api);
  assert.ok(server.seen.some((entry) => entry.path === "/api/v1/vault/sync" && JSON.parse(entry.body).changes.length === 6));
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(report.resolutions.filter((resolution) => resolution.kept === "remote").length, 6);
  for (const id of ids) assert.equal((a.vault.items.get(id)?.data as Login).password, "newer-on-b");
});
