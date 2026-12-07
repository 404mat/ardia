import { test } from "node:test";
import assert from "node:assert/strict";

import type { Login } from "../src/items.ts";
import { syncNow } from "../src/sync.ts";
import { HOST_STORAGE_BYTES, STATE_KEY, StorageError, VAULT_STORAGE_BUDGET, Vault } from "../src/vault.ts";
import type { LocalState } from "../src/vault.ts";
import { device, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { backend } from "./helpers.ts";

function failingWrites(storage: { set(key: string, value: unknown): Promise<void> }) {
  const honest = storage.set.bind(storage);
  const control = { failing: false, writes: 0 };
  storage.set = async (key: string, value: unknown) => {
    control.writes++;
    if (control.failing) throw new Error("plugin storage is limited to 4 MB");
    await honest(key, value);
  };
  return control;
}

test("a save that can't be written to disk changes nothing in memory and says why", async () => {
  const server = new FakeServer();
  const a = await device(server, "disk@example.com", true);
  const kept = await a.vault.save("login", login("Kept", "v1"));
  const control = failingWrites(a.storage);
  const before = JSON.stringify(a.vault.state);
  control.failing = true;
  await assert.rejects(a.vault.save("login", login("Lost", "v2")), (error: Error) => error instanceof StorageError && /nothing changed/.test(error.message));
  await assert.rejects(a.vault.save("login", login("Kept", "edited"), kept.id), StorageError);
  await assert.rejects(a.vault.remove(kept.id), StorageError);
  assert.equal(JSON.stringify(a.vault.state), before);
  assert.deepEqual(a.vault.list().map((item) => (item.data as Login).password), ["v1"]);
  control.failing = false;
  const reloaded = await Vault.load(backend, a.storage, a.vault.state.server, a.vault.state.userId);
  assert.equal(JSON.stringify(reloaded.state), before);
});

test("a pulled page that can't be written leaves the cursor and copies where they were", async () => {
  const server = new FakeServer();
  const a = await device(server, "pulldisk@example.com", true);
  for (let n = 0; n < 3; n++) await a.vault.save("login", login(`Site ${n}`, `pw-${n}`));
  await syncNow(a.vault, a.api);
  const b = await device(server, "pulldisk@example.com", false);
  const control = failingWrites(b.storage);
  control.failing = true;
  await assert.rejects(syncNow(b.vault, b.api), StorageError);
  assert.equal(b.vault.state.cursor, 0);
  assert.deepEqual(b.vault.state.envelopes, {});
  assert.equal(b.vault.list().length, 0);
  control.failing = false;
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.list().length, 3);
  assert.equal((b.storage.data.get(STATE_KEY) as LocalState).cursor, b.vault.state.cursor);
});

test("the vault refuses to outgrow Ardia's 4 MiB plugin storage before it writes", async () => {
  const server = new FakeServer();
  const a = await device(server, "budget@example.com", true);
  const kept = await a.vault.save("login", login("Kept", "v1"));
  const control = failingWrites(a.storage);
  const room = VAULT_STORAGE_BUDGET - JSON.stringify(a.vault.state).length - 400;
  const filler = { ...a.vault.state.envelopes[kept.id], id: "filler-0000000000000000", data: "A".repeat(room), revision: 1 };
  a.vault.state = { ...a.vault.state, envelopes: { ...a.vault.state.envelopes, [filler.id]: filler } };
  const before = JSON.stringify(a.vault.state);
  await assert.rejects(a.vault.save("login", login("Big", "x".repeat(2000))), (error: Error) => error instanceof StorageError && error.message.includes(`${HOST_STORAGE_BYTES / 1024 / 1024} MiB`));
  assert.equal(control.writes, 0);
  assert.equal(JSON.stringify(a.vault.state), before);
  assert.ok(VAULT_STORAGE_BUDGET < HOST_STORAGE_BYTES);
});
