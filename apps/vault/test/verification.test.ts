import { test } from "node:test";
import assert from "node:assert/strict";
import type { VerificationMessage } from "../src/auth.ts";
import { ConfigError, readConfig } from "../src/config.ts";
import { webhookSender } from "../src/mail.ts";
import { BASE, STORES, call, envelope, harness, signUp } from "./support.ts";

const WRAPPED = envelope();
const ENV = { BETTER_AUTH_SECRET: "s".repeat(32), BETTER_AUTH_URL: "https://vault.example", DATABASE_URL: "postgres://x" };

for (const store of STORES) {
  test(`${store}: an unverified account can't claim a vault key until it follows the emailed link`, async () => {
    const sent: VerificationMessage[] = [];
    const h = await harness(store, { requireEmailVerification: true, sendVerificationEmail: async (message) => void sent.push(message) });
    const { token } = await signUp(h, "squat@example.com");
    assert.equal(sent.length, 1);
    assert.equal(sent[0].email, "squat@example.com");
    const refused = await call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: WRAPPED }, token);
    assert.equal(refused.status, 403);
    assert.match(refused.body.error, /verify your email/);
    assert.equal((await call(h, "GET", "/api/v1/vault/key", undefined, token)).status, 403);
    const link = new URL(sent[0].url);
    assert.equal(link.origin, BASE);
    await call(h, "GET", link.pathname + link.search);
    const accepted = await call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: WRAPPED }, token);
    assert.equal(accepted.status, 200);
    assert.equal(accepted.body.keyVersion, 1);
    await h.close();
  });

  test(`${store}: self-hosted and test servers that don't require verification take the key straight away`, async () => {
    const h = await harness(store, { requireEmailVerification: false });
    const { token } = await signUp(h, "dev@example.com");
    const accepted = await call(h, "PUT", "/api/v1/vault/key", { expectedKeyVersion: 0, wrappedKey: WRAPPED }, token);
    assert.equal(accepted.status, 200);
    await h.close();
  });
}

test("verification config needs an https mail webhook with a long token", () => {
  assert.equal(readConfig(ENV).requireEmailVerification, false);
  assert.throws(() => readConfig({ ...ENV, VAULT_REQUIRE_EMAIL_VERIFICATION: "1" }), ConfigError);
  assert.throws(() => readConfig({ ...ENV, VAULT_VERIFICATION_WEBHOOK: "http://mail.example/send", VAULT_VERIFICATION_WEBHOOK_TOKEN: "t".repeat(32) }), ConfigError);
  assert.throws(() => readConfig({ ...ENV, VAULT_VERIFICATION_WEBHOOK: "https://mail.example/send", VAULT_VERIFICATION_WEBHOOK_TOKEN: "short" }), ConfigError);
  const config = readConfig({ ...ENV, VAULT_REQUIRE_EMAIL_VERIFICATION: "true", VAULT_VERIFICATION_WEBHOOK: "https://mail.example/send", VAULT_VERIFICATION_WEBHOOK_TOKEN: "t".repeat(32) });
  assert.equal(config.requireEmailVerification, true);
  assert.equal(config.verificationWebhook, "https://mail.example/send");
});

test("the webhook sender posts the link with its bearer token and fails loudly when the relay refuses", async () => {
  const seen: { url: string; init: RequestInit }[] = [];
  let status = 202;
  const fetcher: typeof fetch = async (input, init = {}) => {
    seen.push({ url: input instanceof Request ? input.url : String(input), init });
    return new Response(null, { status });
  };
  const send = webhookSender("https://mail.example/send", "t".repeat(32), fetcher);
  await send({ email: "me@example.com", url: "https://vault.example/api/auth/verify-email?token=abc" });
  assert.equal(seen[0].url, "https://mail.example/send");
  assert.equal((seen[0].init.headers as Record<string, string>).authorization, `Bearer ${"t".repeat(32)}`);
  const body = JSON.parse(String(seen[0].init.body));
  assert.equal(body.to, "me@example.com");
  assert.match(body.text, /verify-email\?token=abc/);
  status = 500;
  await assert.rejects(send({ email: "me@example.com", url: "https://vault.example/x" }), /mail relay answered 500/);
});
