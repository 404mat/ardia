import { test } from "node:test";
import assert from "node:assert/strict";
import { Controller } from "../../../extras/plugins/cloud-vault/src/controller.ts";
import type { Login } from "../../../extras/plugins/cloud-vault/src/items.ts";
import { backend, clock, fromFetch, memoryClipboard, memorySecrets, memoryStorage } from "../../../extras/plugins/cloud-vault/test/helpers.ts";
import { MAX_RESPONSE_BYTES } from "../src/repository.ts";
import { BASE, harness } from "./support.ts";
import type { Harness } from "./support.ts";

const MASTER = "a long and unguessable master password";

function device(h: Harness) {
  const time = clock();
  const controller = new Controller({
    http: fromFetch(h.fetch),
    backend,
    secrets: memorySecrets(),
    storage: memoryStorage(),
    clipboard: memoryClipboard(),
    activeUrl: () => "https://github.com/login",
    now: time.now,
  });
  return { controller, time };
}

async function connect(h: Harness, create: boolean) {
  const made = device(h);
  await made.controller.start();
  await made.controller.configure(BASE);
  await (create ? made.controller.signUp("e2e@example.com", MASTER) : made.controller.signIn("e2e@example.com", MASTER));
  assert.equal(made.controller.error, null);
  assert.equal(made.controller.phase, "unlocked");
  return made;
}

test("the Cloud Vault plugin syncs two devices through the real server and Postgres without the server seeing a secret", async () => {
  const h = await harness("postgres");
  const a = await connect(h, true);
  const github = await a.controller.save("login", { title: "GitHub", username: "octo", password: "gh-very-secret", urls: ["https://github.com"], totp: "JBSWY3DPEHPK3PXP" });
  const card = await a.controller.save("card", { title: "Travel card", number: "4111111111111111", expiry: "12/29", code: "987" });
  assert.ok(github && card);
  const b = await connect(h, false);
  assert.deepEqual(
    b.controller.list("").map((summary) => summary.title),
    ["GitHub", "Travel card"],
  );
  const fill = await b.controller.broker.fill({ url: "https://github.com/login", frameId: 0, tabActive: true }, github.id);
  assert.ok(fill.ok && fill.password === "gh-very-secret" && /^\d{6}$/.test(fill.totp ?? ""));

  b.time.advance(5_000);
  await b.controller.save("login", { ...(b.controller.item(github.id)!.data as Login), password: "rotated-from-b" }, github.id);
  await b.controller.remove(card.id);
  await a.controller.sync();
  assert.equal((a.controller.item(github.id)!.data as Login).password, "rotated-from-b");
  assert.equal(a.controller.item(card.id), null);

  const pool = h.pool!;
  const rows = await pool.query<{ data: string | null; deleted: boolean }>("SELECT data, deleted FROM vault_items");
  const keys = await pool.query<{ wrapped_key: string }>("SELECT wrapped_key FROM vault_keys");
  const accounts = await pool.query<{ password: string }>(`SELECT password FROM "account"`);
  const users = await pool.query<{ kdf: string }>(`SELECT kdf FROM "user"`);
  const stored = JSON.stringify([rows.rows, keys.rows, accounts.rows, users.rows]);
  for (const secret of ["gh-very-secret", "rotated-from-b", "4111111111111111", "GitHub", "octo", "JBSWY3DPEHPK3PXP", MASTER]) {
    assert.ok(!stored.includes(secret), `the server stored ${secret}`);
  }
  assert.ok(rows.rows.some((row) => row.deleted && row.data === null));
  await h.close();
});

test("a wrong master password can't sign in, and a lost session leaves the vault signed out", async () => {
  const h = await harness("postgres");
  const a = await connect(h, true);
  const intruder = device(h);
  await intruder.controller.start();
  await intruder.controller.configure(BASE);
  await intruder.controller.signIn("e2e@example.com", "not the master password at all");
  assert.equal(intruder.controller.phase, "signedOut");
  assert.match(intruder.controller.error ?? "", /email or master password is wrong/);
  const devices = await a.controller.devices();
  assert.equal(devices?.length, 1);
  await a.controller.signOut();
  assert.equal(a.controller.phase, "signedOut");
  await h.close();
});

test("the plugin pulls a vault bigger than one response from the real server in byte-capped pages, each item exactly once", async () => {
  const h = await harness("postgres");
  const a = await connect(h, true);
  const vault = a.controller.vault!;
  const body = "x".repeat(32 * 1024);
  const saved = new Set<string>();
  for (let n = 0; n < 60; n++) saved.add((await vault.save("note", { title: `Note ${n}`, body })).id);
  await a.controller.sync();
  assert.equal(a.controller.error, null);
  assert.deepEqual(vault.state.pending, {});
  const pages: { bytes: number; ids: string[] }[] = [];
  const recording: Harness = {
    ...h,
    fetch: async (request) => {
      const response = await h.fetch(request);
      if (new URL(request.url).pathname !== "/api/v1/vault/items") return response;
      const text = await response.clone().text();
      pages.push({ bytes: Buffer.byteLength(text), ids: (JSON.parse(text).items as { id: string }[]).map((item) => item.id) });
      return response;
    },
  };
  const b = await connect(recording, false);
  assert.ok(pages.length >= 2, `expected several pages, got ${pages.length}`);
  for (const page of pages) assert.ok(page.bytes < MAX_RESPONSE_BYTES, `a page of ${page.bytes} bytes broke the budget`);
  const pulled = pages.flatMap((page) => page.ids);
  assert.equal(pulled.length, 60);
  assert.deepEqual(new Set(pulled), saved);
  assert.deepEqual(new Set(b.controller.list("").map((summary) => summary.id)), saved);
  await h.close();
});
