import { test } from "node:test";
import assert from "node:assert/strict";

import { DIGITS, LOWER, MAX_LENGTH, MIN_LENGTH, SYMBOLS, UPPER, generatePassword, strength, uniformIndex } from "../src/generator.ts";
import { normalizePayload, search, summarize } from "../src/items.ts";
import type { VaultItem } from "../src/items.ts";
import { matchTier, parseOrigin, rankMatches, registrableDomain, sameOrigin } from "../src/matching.ts";
import { backend } from "./helpers.ts";

test("origins parse scheme, host and port and refuse non-web schemes", () => {
  assert.deepEqual(parseOrigin("https://GitHub.com/login?x=1"), { scheme: "https", host: "github.com", port: 443, origin: "https://github.com" });
  assert.deepEqual(parseOrigin("http://localhost:8080"), { scheme: "http", host: "localhost", port: 8080, origin: "http://localhost:8080" });
  assert.equal(parseOrigin("https://bank.com@evil.com/")?.host, "evil.com");
  assert.equal(parseOrigin("https://evil.com/bank.com")?.host, "evil.com");
  assert.equal(parseOrigin("https://bank.com.")?.host, "bank.com");
  for (const bad of ["javascript:alert(1)", "data:text/html,x", "file:///etc/passwd", "ftp://x.com", "https://", "https://a..b", "https://x.com:99999"]) {
    assert.equal(parseOrigin(bad), null, bad);
  }
});

test("origin mode fills the exact site, its www twin and an http-to-https upgrade only", () => {
  assert.equal(matchTier("https://github.com", "https://github.com/login"), "exact");
  assert.equal(matchTier("https://www.github.com", "https://github.com"), "host");
  assert.equal(matchTier("http://github.com", "https://github.com"), "host");
  assert.equal(matchTier("https://github.com", "http://github.com"), null);
  assert.equal(matchTier("https://github.com", "https://gist.github.com"), null);
  assert.equal(matchTier("https://github.com", "https://github.com.evil.com"), null);
  assert.equal(matchTier("https://github.com", "https://github.com:8443"), null);
  assert.equal(matchTier("https://github.com", "https://notgithub.com"), null);
  assert.equal(matchTier("http://intranet.example", "http://intranet.example"), null);
  assert.equal(matchTier("http://localhost:3000", "http://localhost:3000/login"), "exact");
  assert.equal(matchTier("https://10.0.0.1", "https://10.0.0.1"), "exact");
});

test("the www twin only matches inside one registrable domain, never across a public suffix", () => {
  assert.equal(matchTier("https://www.example.com", "https://example.com"), "host");
  assert.equal(matchTier("https://example.com", "https://www.example.com/login"), "host");
  assert.equal(matchTier("https://www.me.github.io", "https://me.github.io"), "host");
  for (const suffix of ["github.io", "co.uk", "duckdns.org"]) {
    for (const mode of ["origin", "site"] as const) {
      assert.equal(matchTier(`https://www.${suffix}`, `https://${suffix}`, mode), null, `www.${suffix} ${mode}`);
      assert.equal(matchTier(`https://${suffix}`, `https://www.${suffix}`, mode), null, `${suffix} ${mode}`);
    }
  }
});

test("site mode reaches subdomains of the same registrable domain and never across public suffixes", () => {
  assert.equal(matchTier("https://accounts.example.com", "https://login.example.com", "site"), "site");
  assert.equal(matchTier("https://example.co.uk", "https://shop.example.co.uk", "site"), "site");
  assert.equal(matchTier("https://a.co.uk", "https://b.co.uk", "site"), null);
  assert.equal(matchTier("https://alice.github.io", "https://mallory.github.io", "site"), null);
  assert.equal(matchTier("https://shop.co.at", "https://bank.co.at", "site"), null);
  assert.equal(matchTier("https://a.com.pl", "https://b.com.pl", "site"), null);
  assert.equal(matchTier("https://login.example.co.at", "https://shop.example.co.at", "site"), "site");
  assert.equal(registrableDomain("bank.org.ng"), "bank.org.ng");
  assert.equal(registrableDomain("org.ng"), null);
  assert.equal(matchTier("https://10.0.0.1", "https://10.0.0.2", "site"), null);
  assert.equal(registrableDomain("a.b.example.com"), "example.com");
  assert.equal(registrableDomain("co.uk"), null);
  assert.equal(registrableDomain("alice.github.io"), "alice.github.io");
  assert.equal(registrableDomain("localhost"), null);
});

test("site mode never crosses a public suffix the list knows, including hosted ones", () => {
  const pairs: [string, string][] = [
    ["https://bank.com.pl", "https://phish.com.pl"],
    ["https://a.github.io", "https://b.github.io"],
    ["https://bank.co.ve", "https://phish.co.ve"],
    ["https://a.ne.jp", "https://b.ne.jp"],
    ["https://a.ac.jp", "https://b.ac.jp"],
    ["https://a.blogspot.com", "https://b.blogspot.com"],
    ["https://a.shinjuku.tokyo.jp", "https://b.shinjuku.tokyo.jp"],
    ["https://a.act.edu.au", "https://b.act.edu.au"],
    ["https://a.school.sch.uk", "https://b.school.sch.uk"],
    ["https://a.myshopify.com", "https://b.myshopify.com"],
    ["https://a.duckdns.org", "https://b.duckdns.org"],
    ["https://a.webflow.io", "https://b.webflow.io"],
    ["https://a.r2.dev", "https://b.r2.dev"],
    ["https://a.us-east-1.compute.amazonaws.com", "https://b.us-east-1.compute.amazonaws.com"],
  ];
  for (const [saved, page] of pairs) {
    assert.equal(matchTier(saved, page, "site"), null, `${saved} -> ${page}`);
    assert.equal(matchTier(page, saved, "site"), null, `${page} -> ${saved}`);
  }
  assert.equal(registrableDomain("login.bank.com.pl"), "bank.com.pl");
  assert.equal(registrableDomain("constructor.prototype"), "constructor.prototype");
  assert.equal(registrableDomain("a.__proto__"), "a.__proto__");
  assert.equal(matchTier("https://bank.co.jp", "https://login.bank.co.jp", "site"), "site");
  assert.equal(matchTier("https://example.io", "https://app.example.io", "site"), "site");
  assert.equal(matchTier("https://www.bank.co.ve", "https://bank.co.ve", "site"), "host");
  assert.ok(sameOrigin("https://x.com/a", "https://X.com:443/b"));
  assert.ok(!sameOrigin("https://x.com", "http://x.com"));
});

test("matches rank exact over host over site, then most recently used", () => {
  const items = [
    { id: "site", urls: ["https://example.com"], match: "site" as const, lastUsedAt: 9 },
    { id: "old", urls: ["https://login.example.com"], lastUsedAt: 1 },
    { id: "new", urls: ["https://login.example.com"], lastUsedAt: 5 },
    { id: "www", urls: ["https://www.login.example.com"] },
    { id: "other", urls: ["https://other.com"] },
  ];
  assert.deepEqual(
    rankMatches(items, "https://login.example.com/").map((ranked) => [ranked.item.id, ranked.tier]),
    [
      ["new", "exact"],
      ["old", "exact"],
      ["www", "host"],
      ["site", "site"],
    ],
  );
});

test("generated passwords have every requested class, the right length and no look-alikes", async () => {
  const random = (count: number) => backend.random(count);
  for (let n = 0; n < 20; n++) {
    const password = await generatePassword(random, { length: 16 });
    assert.equal(password.length, 16);
    assert.ok([LOWER, UPPER, DIGITS, SYMBOLS].every((group) => [...password].some((char) => group.includes(char))));
    assert.doesNotMatch(password, /[0O1lI]/);
  }
  const plain = await generatePassword(random, { length: MIN_LENGTH, symbols: false, digits: false, upper: false });
  assert.match(plain, /^[a-z]+$/);
  await assert.rejects(generatePassword(random, { length: MIN_LENGTH - 1 }));
  await assert.rejects(generatePassword(random, { length: MAX_LENGTH + 1 }));
  assert.equal(strength("aaaa"), "weak");
  assert.equal(strength(await generatePassword(random)), "strong");
});

test("index sampling rejects biased bytes instead of folding them", async () => {
  const bytes = [255, 254, 253, 10];
  const scripted = async (count: number) => Uint8Array.from({ length: count }, () => bytes.shift() ?? 0);
  assert.equal(await uniformIndex(scripted, 100), 10);
  await assert.rejects(uniformIndex(scripted, 0));
});

test("items normalize, validate and summarize without exposing secrets", () => {
  const login = normalizePayload("login", { title: "GitHub", username: "octo", password: "pw", urls: ["https://github.com"], totp: "JBSWY3DPEHPK3PXP" }, 5);
  assert.equal(login.updatedAt, 5);
  assert.throws(() => normalizePayload("login", { title: "x", urls: ["javascript:alert(1)"] }, 1), /http or https/);
  assert.throws(() => normalizePayload("login", { title: "x", totp: "otpauth://hotp/x?secret=AAAA" }, 1), /time-based/);
  assert.throws(() => normalizePayload("login", { username: "x" }, 1), /title is required/);
  const card = normalizePayload("card", { title: "Visa", number: "4111 1111 1111 1111", expiry: "12/29", code: "123" }, 1);
  assert.throws(() => normalizePayload("card", { title: "Visa", number: "4111", expiry: "12/29" }, 1), /12 to 19/);
  assert.throws(() => normalizePayload("card", { title: "Visa", number: "4111111111111111", expiry: "13/29" }, 1), /MM\/YY/);
  const items: VaultItem[] = [
    { id: "a", kind: "login", version: 1, revision: 1, data: login },
    { id: "b", kind: "card", version: 1, revision: 2, data: card },
    { id: "c", kind: "note", version: 1, revision: 3, data: normalizePayload("note", { title: "Alarm codes", body: "1234" }, 1) },
  ];
  const summaries = items.map(summarize);
  assert.equal(summaries[1].subtitle, "•••• 1111");
  assert.equal(summaries[0].hasTotp, true);
  assert.doesNotMatch(JSON.stringify(summaries), /pw|4111 1111|1234|123"/);
  assert.deepEqual(
    search(items, "git").map((summary) => summary.id),
    ["a"],
  );
  assert.deepEqual(
    search(items, "").map((summary) => summary.id),
    ["c", "a", "b"],
  );
});
