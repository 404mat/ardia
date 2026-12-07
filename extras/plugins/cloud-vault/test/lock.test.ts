import { test } from "node:test";
import assert from "node:assert/strict";

import { syncNow } from "../src/sync.ts";
import { LockedError } from "../src/vault.ts";
import { PASSWORD, device, gatedBackend, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

const zeroed = (bytes: Uint8Array) => bytes.every((byte) => byte === 0);

test("locking while unlock is still unwrapping the key keeps the vault locked and wipes the late key", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const a = await device(server, "unwrap@example.com", true, clock(), gate.backend);
  await a.vault.save("login", login("Bank", "bank-secret"));
  a.vault.lock();
  gate.hold("open");
  const unlocking = a.vault.unlock(PASSWORD);
  const reply = await gate.next("open");
  a.vault.lock();
  reply.release();
  await assert.rejects(unlocking, LockedError);
  assert.equal(a.vault.unlocked, false);
  assert.equal(a.vault.vaultKey, null);
  assert.equal(a.vault.items.size, 0);
  assert.equal(reply.result.length, 32);
  assert.ok(zeroed(reply.result));
});

test("locking while unlock is decrypting items leaves no plaintext behind", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const a = await device(server, "decrypt@example.com", true, clock(), gate.backend);
  await a.vault.save("login", login("Bank", "bank-secret"));
  await syncNow(a.vault, a.api);
  a.vault.lock();
  gate.hold("open", 2);
  const unlocking = a.vault.unlock(PASSWORD);
  (await gate.next("open")).release();
  const item = await gate.next("open");
  a.vault.lock();
  item.release();
  await assert.rejects(unlocking, LockedError);
  assert.equal(a.vault.unlocked, false);
  assert.equal(a.vault.vaultKey, null);
  assert.equal(a.vault.items.size, 0);
  assert.equal(a.vault.damaged.size, 0);
});

test("locking during a sync drops the late decrypt and never stores the unverified envelope", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const a = await device(server, "sync@example.com", true, clock(), gate.backend);
  const b = await device(server, "sync@example.com", false, clock(), gate.backend);
  const saved = await a.vault.save("login", login("Mail", "mail-secret"));
  await syncNow(a.vault, a.api);
  gate.hold("open");
  const syncing = syncNow(b.vault, b.api);
  const reply = await gate.next("open");
  const key = b.vault.vaultKey!;
  b.vault.lock();
  reply.release();
  await assert.rejects(syncing, LockedError);
  assert.ok(zeroed(key));
  assert.equal(b.vault.vaultKey, null);
  assert.equal(b.vault.items.size, 0);
  assert.equal(b.vault.state.envelopes[saved.id], undefined);
  await b.vault.unlock(PASSWORD);
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.items.get(saved.id)?.data.title, "Mail");
});

test("locking while a save is sealing refuses the save instead of showing it in a locked vault", async () => {
  const server = new FakeServer();
  const gate = gatedBackend();
  const a = await device(server, "seal@example.com", true, clock(), gate.backend);
  gate.hold("seal");
  const saving = a.vault.save("login", login("Late", "late-secret"));
  const reply = await gate.next("seal");
  a.vault.lock();
  reply.release();
  await assert.rejects(saving, LockedError);
  assert.equal(a.vault.items.size, 0);
  assert.deepEqual(a.vault.state.pending, {});
});
