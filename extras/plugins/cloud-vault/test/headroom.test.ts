import { test } from "node:test";
import assert from "node:assert/strict";

import { syncNow } from "../src/sync.ts";
import { STATE_KEY, StorageError, VAULT_STORAGE_BUDGET, VAULT_WRITE_BUDGET } from "../src/vault.ts";
import type { LocalState, Vault } from "../src/vault.ts";
import { device, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

const sizeOf = (vault: Vault) => JSON.stringify(vault.state).length;

function fillTo(vault: Vault, target: number): void {
  const template = Object.values(vault.state.envelopes)[0]!;
  const filler = { ...template, id: "filler-0000000000000000", data: "", revision: 1 };
  vault.state = { ...vault.state, envelopes: { ...vault.state.envelopes, [filler.id]: filler } };
  const missing = target - sizeOf(vault);
  vault.state = { ...vault.state, envelopes: { ...vault.state.envelopes, [filler.id]: { ...filler, data: "A".repeat(missing) } } };
  assert.equal(sizeOf(vault), target);
}

test("a vault filled to the storage limit can still delete, and the delete frees space and syncs", async () => {
  const server = new FakeServer();
  const email = "full@example.com";
  const a = await device(server, email, true, clock());
  const big = await a.vault.save("note", { title: "Big", body: "x".repeat(30_000) });
  await syncNow(a.vault, a.api);
  fillTo(a.vault, VAULT_STORAGE_BUDGET - 64);
  await assert.rejects(a.vault.save("login", login("More", "pw")), StorageError);
  const before = sizeOf(a.vault);
  await a.vault.remove(big.id);
  assert.ok(sizeOf(a.vault) < before, `${sizeOf(a.vault)} >= ${before}`);
  assert.equal(a.vault.state.pending[big.id]?.deleted, true);
  assert.equal(a.vault.items.has(big.id), false);
  assert.equal((a.storage.data.get(STATE_KEY) as LocalState).pending[big.id]?.deleted, true);
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(server.user(email).items.get(big.id)?.deleted, true);
});

test("a pull too large for this device still lets its queued deletes reach the server", async () => {
  const server = new FakeServer();
  const email = "overflow@example.com";
  const time = clock();
  const a = await device(server, email, true, time);
  const doomed = await a.vault.save("login", login("Doomed", "pw"));
  await syncNow(a.vault, a.api);
  const b = await device(server, email, false, time);
  await syncNow(b.vault, b.api);
  fillTo(a.vault, VAULT_WRITE_BUDGET - 20_000);
  await a.vault.remove(doomed.id);
  for (let n = 0; n < 3; n++) await b.vault.save("note", { title: `Large ${n}`, body: `${n}`.padEnd(30_000, "y") });
  await syncNow(b.vault, b.api);
  await assert.rejects(syncNow(a.vault, a.api), StorageError);
  assert.equal(server.user(email).items.get(doomed.id)?.deleted, true);
});
