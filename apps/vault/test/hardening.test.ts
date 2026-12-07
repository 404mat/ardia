import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { fileURLToPath } from "node:url";
import type { VerificationMessage } from "../src/auth.ts";
import { PGlite } from "@electric-sql/pglite";
import { migrate } from "../src/db.ts";
import type { SqlPool } from "../src/db.ts";
import { PostgresRepository } from "../src/postgres.ts";
import { BASE, KDF, STORES, call, envelope, harness, itemId, pglitePool, signUp } from "./support.ts";

const OTHER_KDF = JSON.stringify({ algorithm: "pbkdf2-sha256", iterations: 600000, salt: "BBBBBBBBBBBBBBBBBBBBBB" });

for (const store of STORES) {
  test(`${store}: only the five Better Auth routes Cloud Vault uses are reachable, even with a valid bearer token`, async () => {
    const h = await harness(store);
    const { token } = await signUp(h, "allow@example.com");
    const hidden: [string, string, unknown?][] = [
      ["GET", "/api/auth/list-sessions"],
      ["POST", "/api/auth/update-user", { kdf: OTHER_KDF }],
      ["GET", "/api/auth/get-session"],
      ["POST", "/api/auth/change-password", { currentPassword: "x", newPassword: "y" }],
      ["POST", "/api/auth/revoke-sessions", {}],
      ["POST", "/api/auth/delete-user", {}],
      ["GET", "/api/auth/sign-in/email"],
      ["GET", "/api/auth/ok"],
    ];
    for (const [method, path, body] of hidden) {
      const answer = await call(h, method, path, body, token);
      assert.equal(answer.status, 404, `${method} ${path}`);
      assert.doesNotMatch(JSON.stringify(answer.body), new RegExp(token.split(".")[0]));
    }
    const prelogin = await call(h, "GET", "/api/v1/prelogin?email=allow%40example.com");
    assert.deepEqual(prelogin.body.kdf, JSON.parse(KDF));
    assert.equal((await call(h, "POST", "/api/auth/sign-out", {}, token)).status, 200);
    await h.close();
  });

  test(`${store}: Better Auth refuses to change an account's kdf even from a server-side update`, async () => {
    const h = await harness(store);
    const { token } = await signUp(h, "kdf@example.com");
    const headers = new Headers({ authorization: `Bearer ${token}` });
    await assert.rejects(h.auth.api.updateUser({ headers, body: { kdf: OTHER_KDF } }), /can't change after sign-up/);
    await h.auth.api.updateUser({ headers, body: { name: "renamed" } });
    const prelogin = await call(h, "GET", "/api/v1/prelogin?email=kdf%40example.com");
    assert.deepEqual(prelogin.body.kdf, JSON.parse(KDF));
    await h.close();
  });

  test(`${store}: every vault data route refuses an unverified account with 403`, async () => {
    const h = await harness(store, { requireEmailVerification: true, sendVerificationEmail: async () => {} });
    const { token } = await signUp(h, "unverified@example.com");
    const routes: [string, string, unknown?][] = [
      ["GET", "/api/v1/vault/key"],
      ["PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: envelope(1, 60) }],
      ["GET", "/api/v1/vault/items?since=0"],
      ["PUT", `/api/v1/vault/items/${itemId(1)}`, { kind: "login", expectedVersion: 0, data: envelope() }],
      ["DELETE", `/api/v1/vault/items/${itemId(1)}`, { version: 1, data: envelope() }],
      ["POST", "/api/v1/vault/sync", { since: 0, changes: [{ id: itemId(1), kind: "login", expectedVersion: 0, data: envelope() }] }],
      ["GET", "/api/v1/vault/session"],
    ];
    for (const [method, path, body] of routes) assert.equal((await call(h, method, path, body, token)).status, 403, `${method} ${path}`);
    assert.equal(await h.repo.getKey((await h.auth.api.getSession({ headers: new Headers({ authorization: `Bearer ${token}` }) }))!.user.id), null);
    await h.close();
  });

  test(`${store}: an unverified account can ask for a fresh link, and resends are rate limited per address`, async () => {
    const sent: VerificationMessage[] = [];
    const h = await harness(store, { requireEmailVerification: true, sendVerificationEmail: async (message) => void sent.push(message) });
    const { token } = await signUp(h, "resend@example.com");
    assert.equal(sent.length, 1);
    const ip = "198.51.100.7";
    for (let n = 0; n < 3; n++) {
      const answer = await call(h, "POST", "/api/auth/send-verification-email", { email: "resend@example.com" }, undefined, {}, ip);
      assert.equal(answer.status, 200, JSON.stringify(answer.body));
    }
    assert.equal(sent.length, 4);
    const limited = await call(h, "POST", "/api/auth/send-verification-email", { email: "resend@example.com" }, undefined, {}, ip);
    assert.equal(limited.status, 429);
    assert.equal(sent.length, 4);
    const link = new URL(sent[3].url);
    assert.equal(link.origin, BASE);
    await call(h, "GET", link.pathname + link.search);
    assert.equal((await call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: envelope(1, 60) }, token)).status, 200);
    await h.close();
  });

  test(`${store}: two devices racing to create the vault key get one key, and the loser sees it`, async () => {
    const h = await harness(store);
    const { token } = await signUp(h, "race@example.com");
    const [a, b] = await Promise.all([
      call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: envelope(1, 60) }, token),
      call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: envelope(2, 60) }, token),
    ]);
    const statuses = [a.status, b.status].sort();
    assert.deepEqual(statuses, [200, 409]);
    const loser = a.status === 409 ? a : b;
    const stored = await call(h, "GET", "/api/v1/vault/key", undefined, token);
    assert.deepEqual(loser.body.current, { keyVersion: 1, wrappedKey: stored.body.wrappedKey });
    await h.close();
  });
}

test("postgres: a lost key-creation race reads the winner on the transaction's own connection", async () => {
  const real = pglitePool(new PGlite());
  await migrate(real);
  await real.query(`INSERT INTO "user" (id, name, email, kdf) VALUES ('u1', 'u1', 'u1@example.com', '{}')`);
  await real.query("INSERT INTO vault_keys (user_id, key_version, wrapped_key) VALUES ('u1', 1, $1)", [envelope(9, 60)]);
  let held = 0;
  let connections = 0;
  const guarded: SqlPool = {
    async connect() {
      const client = await real.connect();
      held++;
      connections++;
      return { query: client.query, release: () => { held--; client.release(); } };
    },
    query(text, params) {
      if (held > 0) return Promise.reject(new Error("a second connection while the transaction holds the first"));
      return real.query(text, params);
    },
    end: () => real.end(),
  };
  const written = await new PostgresRepository(guarded).createKey("u1", envelope(1, 60));
  assert.deepEqual(written, { ok: false, current: { keyVersion: 1, wrappedKey: envelope(9, 60) } });
  assert.equal(connections, 1);
  assert.equal(held, 0);
  await real.end();
});

test("service code and tests never bypass the type checker with double casts", () => {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const bypass = new RegExp(`as ${"unknown"} as|as ${"never"}\\b`);
  const files = ["src", "test"].flatMap((dir) => readdirSync(`${root}${dir}`).filter((name) => name.endsWith(".ts")).map((name) => `${dir}/${name}`));
  assert.ok(files.includes("test/schema.test.ts") && files.includes("test/verification.test.ts"));
  for (const file of files) assert.doesNotMatch(readFileSync(`${root}${file}`, "utf8"), bypass, file);
});
