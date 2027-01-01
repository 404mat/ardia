import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read } from "../../../scripts/lib/gpui-source.mjs";

const SOURCE = "crates/import-readers/src/firefox_logins.rs";

function derBoundsViolations(source) {
  const code = production(source);
  const violations = [];
  if (!/const MAX_OID_BYTES:\s*usize\s*=\s*64;/.test(code)) violations.push("missing MAX_OID_BYTES = 64");
  if (!/const MAX_INTEGER_BYTES:\s*usize\s*=\s*9;/.test(code)) violations.push("missing MAX_INTEGER_BYTES = 9");
  if (!/fn integer\(&self\)\s*->\s*Option<u64>/.test(code)) violations.push("integer must return Option<u64>");
  const oid = functionBody(code, "oid") ?? "";
  if (/<<\s*7\b|\bwrapping_shl\b/.test(oid)) violations.push("oid uses unchecked shift");
  for (const [pattern, message] of [
    [/self\.tag\s*!=\s*0x06\b/, "oid missing tag 0x06 check"],
    [/self\.content\.len\(\)\s*>\s*MAX_OID_BYTES\b/, "oid missing MAX_OID_BYTES check"],
    [/self\.content\.last\(\)\?\s*&\s*0x80\s*!=\s*0/, "oid missing trailing continuation byte check"],
    [/value\s*==\s*0\s*&&\s*\*byte\s*==\s*0x80/, "oid missing non-minimal leading 0x80 check"],
    [/\.checked_mul\(128\)\?/, "oid missing checked_mul(128)"],
  ]) {
    if (!pattern.test(oid)) violations.push(message);
  }
  const integer = functionBody(code, "integer") ?? "";
  if (/\bwrapping_shl\b|<<\s*8\b/.test(integer)) violations.push("integer uses unchecked shift");
  for (const [pattern, message] of [
    [/self\.tag\s*!=\s*0x02\b/, "integer missing tag 0x02 check"],
    [/self\.content\.len\(\)\s*>\s*MAX_INTEGER_BYTES\b/, "integer missing MAX_INTEGER_BYTES check"],
    [/self\.content\.first\(\)\?\s*&\s*0x80\s*!=\s*0/, "integer missing non-negative sign bit check"],
    [/\.checked_mul\(256\)\?/, "integer missing checked_mul(256)"],
  ]) {
    if (!pattern.test(integer)) violations.push(message);
  }
  return violations;
}

const GOOD = `
const MAX_OID_BYTES: usize = 64;
const MAX_INTEGER_BYTES: usize = 9;
impl Node {
    fn oid(&self) -> Option<String> {
        if self.tag != 0x06 || self.content.len() > MAX_OID_BYTES {
            return None;
        }
        let first = *self.content.first()?;
        if self.content.last()? & 0x80 != 0 {
            return None;
        }
        let mut parts = vec![(first / 40) as u64, (first % 40) as u64];
        let mut value = 0u64;
        for byte in &self.content[1..] {
            if value == 0 && *byte == 0x80 {
                return None;
            }
            value = value.checked_mul(128)? | u64::from(byte & 0x7F);
            if byte & 0x80 == 0 {
                parts.push(value);
                value = 0;
            }
        }
        Some(parts.iter().map(u64::to_string).collect::<Vec<_>>().join("."))
    }

    fn integer(&self) -> Option<u64> {
        if self.tag != 0x02
            || self.content.len() > MAX_INTEGER_BYTES
            || self.content.first()? & 0x80 != 0
        {
            return None;
        }
        self.content
            .iter()
            .try_fold(0u64, |acc, b| Some(acc.checked_mul(256)? | u64::from(*b)))
    }
}
`;

test("the key4.db DER bounds check rejects unchecked shifts and missing checks", () => {
  assert.deepEqual(derBoundsViolations(GOOD), []);
  for (const [label, from, to, expected] of [
    ["unchecked << 7 in oid", "value.checked_mul(128)?", "(value << 7)", "oid uses unchecked shift"],
    ["wrapping_shl in integer", "acc.checked_mul(256)?", "acc.wrapping_shl(8)", "integer uses unchecked shift"],
    ["unchecked << 8 in integer", "acc.checked_mul(256)?", "(acc << 8)", "integer uses unchecked shift"],
    ["missing 0x02 tag check", "self.tag != 0x02\n            || ", "", "integer missing tag 0x02 check"],
    ["missing 0x06 tag check", "self.tag != 0x06 || ", "", "oid missing tag 0x06 check"],
    ["missing sign-bit check", "|| self.content.first()? & 0x80 != 0", "", "integer missing non-negative sign bit check"],
    ["missing MAX_INTEGER_BYTES bound", "self.content.len() > MAX_INTEGER_BYTES\n            || ", "", "integer missing MAX_INTEGER_BYTES check"],
    ["missing MAX_OID_BYTES bound", "|| self.content.len() > MAX_OID_BYTES", "", "oid missing MAX_OID_BYTES check"],
    ["missing trailing continuation-byte check", "if self.content.last()? & 0x80 != 0 {\n            return None;\n        }\n", "", "oid missing trailing continuation byte check"],
    ["missing non-minimal 0x80 check", "if value == 0 && *byte == 0x80 {\n                return None;\n            }\n", "", "oid missing non-minimal leading 0x80 check"],
    ["missing Option<u64> return type", "fn integer(&self) -> Option<u64>", "fn integer(&self) -> u64", "integer must return Option<u64>"],
  ]) {
    const mutated = GOOD.replace(from, to);
    assert.notEqual(mutated, GOOD, label);
    assert.ok(derBoundsViolations(mutated).includes(expected), `${label}: ${JSON.stringify(derBoundsViolations(mutated))}`);
  }
});

test("Firefox key4.db DER decoding validates tags, lengths, signs, OID framing and checked arithmetic (#20249)", () => {
  assert.deepEqual(derBoundsViolations(read(SOURCE)), []);
});
