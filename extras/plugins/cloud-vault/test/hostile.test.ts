import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

import { ConflictError } from "../src/api.ts";
import type { Page } from "../src/api.ts";
import { fromBase64, toBase64Url } from "../src/bytes.ts";
import type { Login } from "../src/items.ts";
import { MAX_VERSION } from "../src/pages.ts";
import { MAX_SYNC_PAGES, syncNow } from "../src/sync.ts";
import { device, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";
import { clock } from "./helpers.ts";

function tamper(data: string): string {
  const raw = fromBase64(data);
  raw[raw.length - 1] ^= 1;
  return toBase64Url(raw);
}

async function synced(email: string) {
  const server = new FakeServer();
  const time = clock();
  const a = await device(server, email, true, time);
  const item = await a.vault.save("login", login("Bank", "v1"));
  await syncNow(a.vault, a.api);
  return { server, time, a, item, user: server.user(email) };
}

test("an unauthenticated 409 with another kind never discards a queued delete", async () => {
  const { a, item, user } = await synced("forged-409@example.com");
  await a.vault.remove(item.id);
  const queued = { ...a.vault.state.pending[item.id] };
  const known = user.items.get(item.id)!;
  const forged = { ...known, kind: "note", version: known.version + 1, revision: known.revision + 1, data: tamper(known.data) };
  const honest = a.api.sync.bind(a.api);
  a.api.sync = async () => {
    throw new ConflictError({ conflicts: [forged] });
  };
  await assert.rejects(syncNow(a.vault, a.api), /kept changing/);
  assert.deepEqual(a.vault.state.pending[item.id], queued);
  assert.ok(a.vault.rejected.has(item.id));
  a.api.sync = honest;
  await syncNow(a.vault, a.api);
  assert.deepEqual(a.vault.state.pending, {});
  assert.equal(user.items.get(item.id)?.deleted, true);
});

for (const version of [Number.MAX_SAFE_INTEGER, MAX_VERSION]) {
  test(`a rejected envelope at version ${version} never moves a queued edit's base past what the server accepts`, async () => {
    const { time, a, item, user } = await synced(`version-${version}@example.com`);
    time.advance(1000);
    await a.vault.save("login", login("Bank", "local-edit"), item.id);
    const good = user.items.get(item.id)!;
    user.cursor += 1;
    user.items.set(item.id, { ...good, version, revision: user.cursor, data: tamper(good.data) });
    await syncNow(a.vault, a.api).catch(() => {});
    assert.equal(a.vault.state.pending[item.id].baseVersion, 1);
    assert.equal(a.vault.state.pending[item.id].version, 2);
    user.items.set(item.id, good);
    await syncNow(a.vault, a.api);
    assert.deepEqual(a.vault.state.pending, {});
    assert.equal(user.items.get(item.id)?.version, 2);
    assert.equal((a.vault.items.get(item.id)?.data as Login).password, "local-edit");
  });
}

test("the client's version ceiling matches the vault service's", () => {
  const routes = readFileSync(new URL("../../../../apps/vault/src/routes.ts", import.meta.url), "utf8");
  const ceiling = Number(/const Version = t\.Integer\(\{ minimum: 0, maximum: ([\d_]+) \}\)/.exec(routes)?.[1].replace(/_/g, ""));
  assert.equal(ceiling + 1, MAX_VERSION);
});

test("one sync never fetches more than its page budget, even across push continuations and truncated conflicts", async () => {
  const { time, a, item } = await synced("budget-pages@example.com");
  time.advance(1000);
  await a.vault.save("login", login("Bank", "queued"), item.id);
  const known = a.vault.state.envelopes[item.id];
  let revision = a.vault.state.cursor;
  let calls = 0;
  a.api.pull = async (): Promise<Page> => {
    calls++;
    revision++;
    return { items: [{ ...known, revision }], nextRevision: revision, hasMore: calls % 60 !== 0 };
  };
  a.api.sync = async () => {
    throw new ConflictError({ conflicts: [], conflictsTruncated: true });
  };
  await assert.rejects(syncNow(a.vault, a.api));
  assert.ok(calls <= MAX_SYNC_PAGES, `${calls} pages`);
  assert.equal(calls, MAX_SYNC_PAGES);
});
