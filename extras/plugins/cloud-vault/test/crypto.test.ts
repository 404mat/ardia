import { test } from "node:test";
import assert from "node:assert/strict";

import { equalBytes, fromBase64, fromUtf8, toBase64, toBase64Url, utf8 } from "../src/bytes.ts";
import {
  KDF_ITERATIONS,
  VaultCryptoError,
  authSecret,
  deriveAccountKeys,
  itemAad,
  keyAad,
  newKdf,
  newVaultKey,
  open,
  openItem,
  pad,
  sealItem,
  unpad,
  unwrapVaultKey,
  validKdf,
  wrapVaultKey,
} from "../src/crypto.ts";
import type { ItemHeader, KdfParams } from "../src/crypto.ts";
import { backend, engine } from "./helpers.ts";

const KDF: KdfParams = { algorithm: "pbkdf2-sha256", iterations: KDF_ITERATIONS, salt: "c2FsdHNhbHRzYWx0c2FsdA" };
const HEADER: ItemHeader = { userId: "user-1", itemId: "item-0000000000000001", version: 1, kind: "login" };
const LOGIN = { title: "GitHub", username: "octo", password: "correct horse battery staple", urls: ["https://github.com"], updatedAt: 1 };

async function rejectsWith(work: Promise<unknown>, code: "tampered" | "format") {
  await assert.rejects(work, (error: unknown) => error instanceof VaultCryptoError && error.code === code);
}

function flipped(envelope: string, at: number): string {
  const raw = fromBase64(envelope);
  raw[at] ^= 1;
  return toBase64Url(raw);
}

test("byte helpers round-trip UTF-8 and base64 like Node does", () => {
  for (const text of ["", "plain", "pässwörd", "🔐 vault 🗝️", "\u0000\u007f\u0080߿ࠀ￿"]) {
    assert.deepEqual([...utf8(text)], [...Buffer.from(text, "utf8")]);
    assert.equal(fromUtf8(utf8(text)), text);
  }
  const bytes = Uint8Array.from({ length: 257 }, (_, n) => (n * 37) & 255);
  assert.equal(toBase64(bytes), Buffer.from(bytes).toString("base64"));
  assert.equal(toBase64Url(bytes), Buffer.from(bytes).toString("base64url"));
  assert.deepEqual([...fromBase64(Buffer.from(bytes).toString("base64url"))], [...bytes]);
  assert.throws(() => fromBase64("a$b"));
  assert.ok(equalBytes(utf8("a"), utf8("a")));
  assert.ok(!equalBytes(utf8("a"), utf8("b")));
});

test("the master password derives the same auth and wrapping keys every time, and they differ", async () => {
  const first = await deriveAccountKeys(backend, "correct horse battery staple", KDF);
  const again = await deriveAccountKeys(backend, "correct horse battery staple", KDF);
  const other = await deriveAccountKeys(backend, "correct horse battery stapler", KDF);
  assert.ok(equalBytes(first.authKey, again.authKey));
  assert.ok(equalBytes(first.wrapKey, again.wrapKey));
  assert.ok(!equalBytes(first.authKey, first.wrapKey));
  assert.ok(!equalBytes(first.authKey, other.authKey));
  assert.equal(authSecret(first.authKey).length, 43);
  assert.ok(!authSecret(first.authKey).includes("correct"));
});

test("passwords are NFKC-normalized so the same characters typed differently unlock the vault", async () => {
  const composed = await deriveAccountKeys(backend, "café-ﬁle", KDF);
  const decomposed = await deriveAccountKeys(backend, "café-file", KDF);
  assert.ok(equalBytes(composed.wrapKey, decomposed.wrapKey));
});

test("kdf settings are refused when weak, malformed or from an unknown algorithm", async () => {
  assert.deepEqual(validKdf(KDF), KDF);
  assert.equal(validKdf({ ...KDF, iterations: 1000 }), null);
  assert.equal(validKdf({ ...KDF, iterations: 20_000_000 }), null);
  assert.equal(validKdf({ ...KDF, algorithm: "md5" }), null);
  assert.equal(validKdf({ ...KDF, salt: "c2hvcnQ" }), null);
  assert.equal(validKdf({ ...KDF, salt: "not base64!" }), null);
  assert.equal(validKdf(null), null);
  await assert.rejects(deriveAccountKeys(backend, "x", { ...KDF, iterations: 10 }), VaultCryptoError);
  const fresh = await newKdf(backend);
  assert.deepEqual(validKdf(fresh), fresh);
  assert.notEqual((await newKdf(backend)).salt, fresh.salt);
});

test("the vault key wraps and unwraps only with the right key, user and version", async () => {
  const keys = await deriveAccountKeys(backend, "correct horse battery staple", KDF);
  const wrong = await deriveAccountKeys(backend, "wrong password entirely", KDF);
  const vaultKey = await newVaultKey(backend);
  const wrapped = await wrapVaultKey(backend, keys.wrapKey, vaultKey, "user-1", 1);
  assert.ok(equalBytes(await unwrapVaultKey(backend, keys.wrapKey, wrapped, "user-1", 1), vaultKey));
  await rejectsWith(unwrapVaultKey(backend, wrong.wrapKey, wrapped, "user-1", 1), "tampered");
  await rejectsWith(unwrapVaultKey(backend, keys.wrapKey, wrapped, "user-2", 1), "tampered");
  await rejectsWith(unwrapVaultKey(backend, keys.wrapKey, wrapped, "user-1", 2), "tampered");
  await rejectsWith(unwrapVaultKey(backend, keys.authKey, wrapped, "user-1", 1), "tampered");
  assert.ok(!wrapped.includes(toBase64Url(vaultKey).slice(0, 12)));
});

test("an item seals to opaque ciphertext and opens back to the same payload", async () => {
  const vaultKey = await newVaultKey(backend);
  const sealed = await sealItem(backend, vaultKey, HEADER, LOGIN);
  assert.equal(fromBase64(sealed)[0], 1);
  assert.doesNotMatch(Buffer.from(fromBase64(sealed)).toString("latin1"), /octo|staple|github/i);
  assert.deepEqual(await openItem(backend, vaultKey, HEADER, sealed), LOGIN);
  assert.notEqual(await sealItem(backend, vaultKey, HEADER, LOGIN), sealed);
});

test("tampering is caught: wrong key, flipped bits, swapped item, replayed version, other user or kind", async () => {
  const vaultKey = await newVaultKey(backend);
  const sealed = await sealItem(backend, vaultKey, HEADER, LOGIN);
  await rejectsWith(openItem(backend, await newVaultKey(backend), HEADER, sealed), "tampered");
  for (const at of [1, 12, 20, fromBase64(sealed).length - 1]) await rejectsWith(openItem(backend, vaultKey, HEADER, flipped(sealed, at)), "tampered");
  await rejectsWith(openItem(backend, vaultKey, { ...HEADER, itemId: "item-0000000000000002" }, sealed), "tampered");
  await rejectsWith(openItem(backend, vaultKey, { ...HEADER, version: 2 }, sealed), "tampered");
  await rejectsWith(openItem(backend, vaultKey, { ...HEADER, userId: "user-2" }, sealed), "tampered");
  await rejectsWith(openItem(backend, vaultKey, { ...HEADER, kind: "note" }, sealed), "tampered");
  await rejectsWith(openItem(backend, vaultKey, HEADER, flipped(sealed, 0)), "format");
  await rejectsWith(openItem(backend, vaultKey, HEADER, "AQID"), "format");
  await rejectsWith(openItem(backend, vaultKey, HEADER, "not*base64"), "format");
  await rejectsWith(open(backend, vaultKey, sealed.slice(0, 40), itemAad(HEADER)), "tampered");
});

test("associated data names the protocol, user, item, version, kind and schema", () => {
  assert.equal(fromUtf8(itemAad(HEADER)), "acv1|item|user-1|item-0000000000000001|1|login|1");
  assert.equal(fromUtf8(keyAad("user-1", 3)), "acv1|key|user-1|3|1");
});

test("padding hides small differences in item size", async () => {
  const vaultKey = await newVaultKey(backend);
  const short = await sealItem(backend, vaultKey, HEADER, { ...LOGIN, password: "a" });
  const longer = await sealItem(backend, vaultKey, HEADER, { ...LOGIN, password: "a".repeat(100) });
  assert.equal(short.length, longer.length);
  assert.deepEqual([...unpad(pad(utf8("hello")))], [...utf8("hello")]);
  assert.equal(pad(new Uint8Array(252)).length, 256);
  assert.equal(pad(new Uint8Array(253)).length, 512);
  assert.throws(() => unpad(Uint8Array.of(0, 0, 1, 0)), VaultCryptoError);
  await rejectsWith(sealItem(backend, vaultKey, HEADER, { body: "x".repeat(60_000) }), "format");
});

test("the companion's crypto engine refuses unknown operations and unsafe parameters", async () => {
  await assert.rejects(engine("eval", {}), /unknown crypto operation/);
  await assert.rejects(engine("__proto__", {}), /unknown crypto operation/);
  await assert.rejects(engine("random", { length: 0 }), /whole number/);
  await assert.rejects(engine("random", { length: 5000 }), /whole number/);
  await assert.rejects(engine("pbkdf2", { password: "", salt: "", iterations: 0, length: 32 }), /whole number/);
  await assert.rejects(engine("hmac", { hash: "MD5", key: "", data: "" }), /hash must be/);
  const random = (await engine("random", { length: 32 })) as string;
  assert.equal(Buffer.from(random, "base64").length, 32);
});
