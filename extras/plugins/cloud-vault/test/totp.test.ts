import { test } from "node:test";
import assert from "node:assert/strict";

import { base32Decode, base32Encode, counterBytes, parseTotp, totpAt, truncate } from "../src/totp.ts";
import type { TotpConfig } from "../src/totp.ts";
import { backend } from "./helpers.ts";

const SEEDS = {
  "SHA-1": "12345678901234567890",
  "SHA-256": "12345678901234567890123456789012",
  "SHA-512": "1234567890123456789012345678901234567890123456789012345678901234",
} as const;

const RFC_6238: [number, string, string, string][] = [
  [59, "94287082", "46119246", "90693936"],
  [1111111109, "07081804", "68084774", "25091201"],
  [1111111111, "14050471", "67062674", "99943326"],
  [1234567890, "89005924", "91819424", "93441116"],
  [2000000000, "69279037", "90698825", "38618901"],
  [20000000000, "65353130", "77737706", "47863826"],
];

function config(algorithm: keyof typeof SEEDS): TotpConfig {
  return { secret: base32Encode(Buffer.from(SEEDS[algorithm])), algorithm, digits: 8, period: 30 };
}

test("RFC 6238 test vectors pass for SHA-1, SHA-256 and SHA-512", async () => {
  for (const [seconds, sha1, sha256, sha512] of RFC_6238) {
    assert.equal((await totpAt(backend, config("SHA-1"), seconds * 1000)).code, sha1, `SHA-1 at ${seconds}`);
    assert.equal((await totpAt(backend, config("SHA-256"), seconds * 1000)).code, sha256, `SHA-256 at ${seconds}`);
    assert.equal((await totpAt(backend, config("SHA-512"), seconds * 1000)).code, sha512, `SHA-512 at ${seconds}`);
  }
});

test("six-digit codes keep leading zeros and report the seconds left", async () => {
  const six = { ...config("SHA-1"), digits: 6 };
  const at = await totpAt(backend, six, 1111111109 * 1000);
  assert.equal(at.code, "081804");
  assert.equal(at.remaining, 30 - (1111111109 % 30));
  assert.equal(truncate(Uint8Array.from({ length: 20 }, () => 0), 6), "000000");
  assert.deepEqual([...counterBytes(2 ** 40 + 5)], [0, 0, 1, 0, 0, 0, 0, 5]);
});

test("base32 decodes RFC 4648 vectors and ignores case, spaces and padding", () => {
  assert.equal(Buffer.from(base32Decode("MZXW6YTBOI======")).toString(), "foobar");
  assert.equal(Buffer.from(base32Decode("mzxw 6ytb oi")).toString(), "foobar");
  assert.equal(base32Encode(Buffer.from("foobar")), "MZXW6YTBOI");
  assert.throws(() => base32Decode("MZXW1"), /base32/);
});

test("otpauth links parse issuer, account, algorithm, digits and period", () => {
  const parsed = parseTotp("otpauth://totp/GitHub:octo%40example.com?secret=JBSWY3DPEHPK3PXP&issuer=GitHub&algorithm=SHA256&digits=8&period=60");
  assert.deepEqual(parsed, { secret: "JBSWY3DPEHPK3PXP", algorithm: "SHA-256", digits: 8, period: 60, issuer: "GitHub", account: "octo@example.com" });
  const defaults = parseTotp("otpauth://totp/Example?secret=jbswy3dpehpk3pxp");
  assert.deepEqual(defaults, { secret: "JBSWY3DPEHPK3PXP", algorithm: "SHA-1", digits: 6, period: 30, account: "Example" });
  assert.equal(parseTotp("otpauth://totp/Label:me?secret=JBSWY3DPEHPK3PXP").issuer, "Label");
  assert.deepEqual(parseTotp("  JBSW Y3DP EHPK 3PXP "), { secret: "JBSWY3DPEHPK3PXP", algorithm: "SHA-1", digits: 6, period: 30 });
});

test("unsafe or unsupported code setups are refused", () => {
  assert.throws(() => parseTotp("otpauth://hotp/x?secret=JBSWY3DPEHPK3PXP&counter=1"), /time-based/);
  assert.throws(() => parseTotp("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=4"), /6 to 8/);
  assert.throws(() => parseTotp("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&digits=9"), /6 to 8/);
  assert.throws(() => parseTotp("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&period=1"), /period/);
  assert.throws(() => parseTotp("otpauth://totp/x?secret=JBSWY3DPEHPK3PXP&algorithm=MD5"), /algorithm/);
  assert.throws(() => parseTotp("otpauth://totp/x"), /no secret/);
  assert.throws(() => parseTotp(`otpauth://totp/x?secret=${"A".repeat(3000)}`), /too long/);
  assert.throws(() => parseTotp(""), /empty/);
  assert.throws(() => parseTotp("JBSWY3DP", true), /too short/);
  assert.equal(parseTotp("JBSWY3DP").secret, "JBSWY3DP");
});
