import { test } from "node:test";
import assert from "node:assert/strict";

import type { Envelope, Page } from "../src/api.ts";
import { SyncProtocolError, checkedPage } from "../src/pages.ts";
import { MAX_PULL_PAGES, pull, syncNow } from "../src/sync.ts";
import { device, login } from "./devices.ts";
import { FakeServer } from "./fakeServer.ts";

async function seeded(email: string) {
  const server = new FakeServer();
  const a = await device(server, email, true);
  for (let n = 0; n < 4; n++) await a.vault.save("login", login(`Site ${n}`, `pw-${n}`));
  await syncNow(a.vault, a.api);
  const b = await device(server, email, false);
  const items = [...server.user(email).items.values()].sort((x, y) => x.revision - y.revision);
  return { server, a, b, items };
}

function page(items: Envelope[], nextRevision: number, hasMore: boolean): Page {
  return { items, nextRevision, hasMore };
}

test("page checks accept honest pages and refuse bad cursors", () => {
  const item = (revision: number) => ({ revision });
  assert.deepEqual(checkedPage({ items: [item(3), item(5)], nextRevision: 5, hasMore: true }, 2).cursor, 5);
  assert.deepEqual(checkedPage({ items: [], nextRevision: 7, hasMore: false }, 7).cursor, 7);
  const bad: [unknown, number][] = [
    [{ items: [item(5), item(4)], nextRevision: 5, hasMore: false }, 0],
    [{ items: [item(5), item(5)], nextRevision: 5, hasMore: false }, 0],
    [{ items: [item(2)], nextRevision: 2, hasMore: false }, 2],
    [{ items: [item(3)], nextRevision: 900, hasMore: false }, 0],
    [{ items: [], nextRevision: 9, hasMore: false }, 0],
    [{ items: [], nextRevision: 0, hasMore: true }, 0],
    [{ items: [item(1.5)], nextRevision: 1.5, hasMore: false }, 0],
    [{ items: [item(Number.MAX_SAFE_INTEGER + 2)], nextRevision: Number.MAX_SAFE_INTEGER + 2, hasMore: false }, 0],
    [{ items: [item(-1)], nextRevision: -1, hasMore: false }, -2],
    [{ items: "nope", nextRevision: 0, hasMore: false }, 0],
    [null, 0],
  ];
  for (const [raw, since] of bad) assert.throws(() => checkedPage(raw, since), SyncProtocolError, JSON.stringify(raw));
});

test("a pull page whose revisions go backwards stops sync without moving the cursor", async () => {
  const { b, items } = await seeded("order@example.com");
  b.api.pull = async () => page([items[2], items[1]], items[1].revision, false);
  await assert.rejects(pull(b.vault, b.api), SyncProtocolError);
  assert.equal(b.vault.state.cursor, 0);
  assert.equal(b.vault.list().length, 0);
});

test("a server that jumps the cursor past what it sent can't make the device skip updates", async () => {
  const { server, b, items } = await seeded("jump@example.com");
  const honest = b.api.pull.bind(b.api);
  b.api.pull = async () => page([items[0]], items[items.length - 1].revision + 1000, false);
  await assert.rejects(pull(b.vault, b.api), SyncProtocolError);
  assert.equal(b.vault.state.cursor, 0);
  b.api.pull = honest;
  await syncNow(b.vault, b.api);
  assert.equal(b.vault.list().length, 4);
  assert.equal(b.vault.state.cursor, Math.max(...[...server.user("jump@example.com").items.values()].map((item) => item.revision)));
});

test("hasMore without progress, or more than the page cap, ends with an error instead of hanging", async () => {
  const { b, items } = await seeded("stuck@example.com");
  let calls = 0;
  b.api.pull = async (since) => {
    calls++;
    return page([], since, true);
  };
  await assert.rejects(pull(b.vault, b.api), SyncProtocolError);
  assert.equal(calls, 1);
  let revision = items[items.length - 1].revision;
  calls = 0;
  b.api.pull = async () => {
    calls++;
    revision++;
    return page([{ ...items[0], revision }], revision, true);
  };
  await assert.rejects(pull(b.vault, b.api), /more than 100 pages/);
  assert.equal(calls, MAX_PULL_PAGES);
});

test("a sync reply that skips the cursor ahead is refused before anything is applied", async () => {
  const { a } = await seeded("push@example.com");
  await a.vault.save("login", login("New", "queued"));
  const before = a.vault.state.cursor;
  const honest = a.api.sync.bind(a.api);
  a.api.sync = async (since, changes) => ({ ...(await honest(since, changes)), nextRevision: before + 500 });
  await assert.rejects(syncNow(a.vault, a.api), SyncProtocolError);
  assert.equal(a.vault.state.cursor, before);
});
