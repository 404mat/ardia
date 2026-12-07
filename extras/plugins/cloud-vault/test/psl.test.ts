import { test } from "node:test";
import assert from "node:assert/strict";

import { matchTier, publicSuffix, registrableDomain } from "../src/matching.ts";
import { PUBLIC_SUFFIX_RULES, PUBLIC_SUFFIX_VERSION } from "../src/psl.ts";

test("the bundled list is the full Mozilla Public Suffix List, ICANN and private sections", () => {
  const rules = new Set(PUBLIC_SUFFIX_RULES);
  assert.ok(rules.size > 10_000, `${rules.size} rules`);
  assert.match(PUBLIC_SUFFIX_VERSION, /^\d{4}-\d{2}-\d{2}_/);
  for (const rule of ["com", "co.uk", "act.edu.au", "*.kawasaki.jp", "!city.kawasaki.jp", "github.io", "blogspot.com", "duckdns.org", "webflow.io", "r2.dev", "*.compute.amazonaws.com", "xn--p1ai"]) {
    assert.ok(rules.has(rule), rule);
  }
  assert.ok(!rules.has("weebly.com"), "the current list no longer carries weebly.com");
  assert.ok(PUBLIC_SUFFIX_RULES.every((rule) => rule === rule.toLowerCase() && !/\s/.test(rule) && rule.length > 0));
});

test("public suffixes follow the list's exact, wildcard and exception rules, longest match first", () => {
  const cases: [string, string, string | null][] = [
    ["mail.google.com", "com", "google.com"],
    ["accounts.google.com", "com", "google.com"],
    ["bbc.co.uk", "co.uk", "bbc.co.uk"],
    ["co.uk", "co.uk", null],
    ["gov.act.edu.au", "act.edu.au", "gov.act.edu.au"],
    ["a.b.act.edu.au", "act.edu.au", "b.act.edu.au"],
    ["home.duckdns.org", "duckdns.org", "home.duckdns.org"],
    ["duckdns.org", "duckdns.org", null],
    ["site.webflow.io", "webflow.io", "site.webflow.io"],
    ["shop.weebly.com", "com", "weebly.com"],
    ["bucket.r2.dev", "r2.dev", "bucket.r2.dev"],
    ["ec2-1-2-3-4.us-east-1.compute.amazonaws.com", "us-east-1.compute.amazonaws.com", "ec2-1-2-3-4.us-east-1.compute.amazonaws.com"],
    ["us-east-1.compute.amazonaws.com", "us-east-1.compute.amazonaws.com", null],
    ["octo.github.io", "github.io", "octo.github.io"],
    ["github.io", "github.io", null],
    ["me.blogspot.com", "blogspot.com", "me.blogspot.com"],
    ["www.city.kawasaki.jp", "kawasaki.jp", "city.kawasaki.jp"],
    ["city.kawasaki.jp", "kawasaki.jp", "city.kawasaki.jp"],
    ["shop.ward.kawasaki.jp", "ward.kawasaki.jp", "shop.ward.kawasaki.jp"],
    ["ward.kawasaki.jp", "ward.kawasaki.jp", null],
    ["www.ck", "ck", "www.ck"],
    ["foo.ck", "foo.ck", null],
    ["Mail.Google.COM.", "com", "google.com"],
    ["example.unlisted", "unlisted", "example.unlisted"],
    ["xn--80ak6aa92e.xn--p1ai", "xn--p1ai", "xn--80ak6aa92e.xn--p1ai"],
  ];
  for (const [host, suffix, site] of cases) {
    assert.equal(publicSuffix(host), suffix, `suffix of ${host}`);
    assert.equal(registrableDomain(host), site, `site of ${host}`);
  }
  assert.equal(publicSuffix("10.0.0.1"), null);
  assert.equal(registrableDomain("localhost"), null);
  assert.equal(registrableDomain("a..b"), null);
});

test("site mode joins subdomains of one registrable domain and nothing else", () => {
  assert.equal(matchTier("https://mail.google.com", "https://accounts.google.com", "site"), "site");
  assert.equal(matchTier("https://mail.google.com", "https://accounts.google.com"), null);
  assert.equal(matchTier("https://login.city.kawasaki.jp", "https://www.city.kawasaki.jp", "site"), "site");
  assert.equal(matchTier("https://a.ward.kawasaki.jp", "https://b.ward.kawasaki.jp", "site"), null);
  assert.equal(matchTier("https://home.duckdns.org", "https://evil.duckdns.org", "site"), null);
  assert.equal(matchTier("https://x.ec2.compute.amazonaws.com", "https://y.ec2.compute.amazonaws.com", "site"), null);
});
