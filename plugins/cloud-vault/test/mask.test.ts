import assert from "node:assert/strict";
import { test } from "node:test";

import { BULLET, hostLabel, maskedEdit } from "../src/mask.ts";
import { parseOrigin } from "../src/matching.ts";

const dots = (count: number) => BULLET.repeat(count);

test("maskedEdit preserves trailing characters on middle inserts, replacements, prepends, appends and backspaces", () => {
  assert.equal(maskedEdit("abcdef", `${dots(2)}X${dots(4)}`), "abXcdef");
  assert.equal(maskedEdit("abcdef", `${dots(2)}XY${dots(2)}`), "abXYef");
  assert.equal(maskedEdit("abcdef", `Z${dots(6)}`), "Zabcdef");
  assert.equal(maskedEdit("abcdef", `${dots(6)}Z`), "abcdefZ");
  assert.equal(maskedEdit("abcdef", dots(4)), "abcd");
  assert.equal(maskedEdit("abcdef", ""), "");
  assert.equal(maskedEdit("abcdef", "newpass"), "newpass");
  assert.equal(maskedEdit("ab", `${dots(2)}X${dots(2)}`), "abX");
});

test("hostLabel names IPv6, IPv4 and domain hosts in lowercase and agrees with parseOrigin", () => {
  const cases: [string | null | undefined, string][] = [
    ["http://[::1]:3000", "[::1]"],
    ["http://[::1]:3000/login", "[::1]"],
    ["https://[2001:db8::1]/login", "[2001:db8::1]"],
    ["https://[2001:DB8::1]/", "[2001:db8::1]"],
    ["http://user:pass@[::1]:8080/a", "[::1]"],
    ["https://me@[2001:DB8::1]/", "[2001:db8::1]"],
    ["https://[::ffff:192.0.2.1]:8443/path?q=1#h", "[::ffff:192.0.2.1]"],
    ["  http://[::1]:3000/login  ", "[::1]"],
    ["http://127.0.0.1:3000/login", "127.0.0.1"],
    ["https://me@Example.com:8443/login", "example.com"],
    ["https://Example.COM.", "example.com"],
    ["https://example.com\\login", "example.com"],
    ["https://[::1]\\login", "[::1]"],
    ["http://[::1]:3000\\login", "[::1]"],
    ["http://user:pass@[::1]:8080\\a", "[::1]"],
    ["https://evil.example\\@good.example/x", "evil.example"],
    ["ardia://settings", ""],
    [null, ""],
    [undefined, ""],
    ["", ""],
    ["http://[::1", ""],
    ["http://[::1]evil.com", ""],
    ["https://[::1\\@good.example/", ""],
    ["http://[]/login", ""],
    ["http://[dead]/login", ""],
    ["http://[::1]:99999/login", ""],
  ];
  for (const [url, expected] of cases) {
    assert.equal(hostLabel(url), expected, String(url));
    if (typeof url === "string") {
      assert.equal(hostLabel(url), parseOrigin(url)?.host ?? "", `agreement for ${url}`);
    }
  }
});
