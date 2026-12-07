import { test } from "node:test";
import assert from "node:assert/strict";
import { ConfigError, readConfig } from "../src/config.ts";
import { RateLimiter, clientIp } from "../src/security.ts";
import { call, harness, password, signUp } from "./support.ts";

const ENV = { BETTER_AUTH_SECRET: "s".repeat(32), BETTER_AUTH_URL: "https://vault.example", DATABASE_URL: "postgres://x" };

test("the client address is the hop the proxy added, never what the client wrote first", () => {
  const at = (value: string, header?: string) => clientIp(new Request("http://x/", { headers: { "x-forwarded-for": value, "fly-client-ip": "198.51.100.7" } }), header);
  assert.equal(at("1.1.1.1, 203.0.113.9"), "203.0.113.9");
  assert.equal(at("203.0.113.9"), "203.0.113.9");
  assert.equal(at("1.1.1.1, not-an-ip"), null);
  assert.equal(at("1.1.1.1, 203.0.113.9", "fly-client-ip"), "198.51.100.7");
  assert.equal(readConfig(ENV).clientIpHeader, "x-forwarded-for");
  assert.equal(readConfig({ ...ENV, VAULT_CLIENT_IP_HEADER: "Fly-Client-IP" }).clientIpHeader, "fly-client-ip");
  assert.throws(() => readConfig({ ...ENV, VAULT_CLIENT_IP_HEADER: "bad header" }), ConfigError);
});

test("the rate limiter never holds more buckets than its cap", () => {
  const clock = { now: 0 };
  const limiter = new RateLimiter(1, 60_000, () => clock.now, 3);
  for (let n = 0; n < 50; n++) limiter.take(`spoofed-${n}`);
  assert.ok(limiter.hits.size <= 3);
  assert.equal(limiter.take("spoofed-49").ok, false);
});

test("a spoofed first forwarded hop neither dodges the per-address limit nor lands in a shared bucket", async () => {
  const h = await harness("memory", { perIpPerMinute: 2 });
  const from = (spoof: string) => ({ "x-forwarded-for": `${spoof}, 203.0.113.9` });
  assert.equal((await call(h, "GET", "/healthz", undefined, undefined, from("10.0.0.1"))).status, 200);
  assert.equal((await call(h, "GET", "/healthz", undefined, undefined, from("10.0.0.2"))).status, 200);
  assert.equal((await call(h, "GET", "/healthz", undefined, undefined, from("10.0.0.3"))).status, 429);
  assert.equal((await call(h, "GET", "/healthz", undefined, undefined, { "x-forwarded-for": "10.0.0.3, 203.0.113.10" })).status, 200);
  await h.close();
});

test("Better Auth's sign-in limit counts each real client separately behind a proxy", async () => {
  const h = await harness("memory", { authRateLimit: true, perIpPerMinute: 1000 });
  await signUp(h, "victim@example.com");
  const attacker = (n: number) => ({ "x-forwarded-for": `10.9.9.${n}, 203.0.113.66` });
  let limited = 0;
  for (let n = 0; n < 8; n++) {
    const answer = await call(h, "POST", "/api/auth/sign-in/email", { email: "victim@example.com", password: password("guess") }, undefined, attacker(n));
    if (answer.status === 429) limited++;
  }
  assert.ok(limited > 0);
  const victim = await call(h, "POST", "/api/auth/sign-in/email", { email: "victim@example.com", password: password("victim@example.com") }, undefined, {
    "x-forwarded-for": "10.0.0.1, 203.0.113.77",
  });
  assert.equal(victim.status, 200);
  await h.close();
});
