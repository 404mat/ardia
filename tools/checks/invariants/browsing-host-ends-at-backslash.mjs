import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read, rust } from "../../../scripts/lib/gpui-source.mjs";

const AUDITED_DIRS = [
  "crates/browsing/src",
  "crates/content-rules/src",
  "crates/mobile/src",
  "crates/mobile-store/src",
  "crates/mobile-sync/src",
  "crates/mobile-ux/src",
];

const missingBackslashSeparators = (source) => {
  const hits = [];
  for (const match of source.matchAll(/\.(?:find|split)\(\s*\[([^\]]*)\]\s*\)/g)) {
    const chars = new Set([...match[1].matchAll(/'((?:\\.|[^'\\]))'/g)].map((m) => m[1]));
    if (chars.has("/") && chars.has("?") && chars.has("#") && !chars.has("\\\\")) {
      hits.push(match[0]);
    }
  }
  return hits;
};

const trimsLeadingSlashAndBackslash = (source) =>
  [...source.matchAll(/\.trim_start_matches\(\s*\[([^\]]*)\]\s*\)/g)].some((match) => {
    const chars = new Set([...match[1].matchAll(/'((?:\\.|[^'\\]))'/g)].map((m) => m[1]));
    return chars.has("/") && chars.has("\\\\");
  });

test("hand-rolled URL host splits in browsing, content-rules, and mobile crates end at backslash (#20250)", () => {
  assert.deepEqual(
    missingBackslashSeparators("let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());"),
    [".find(['/', '?', '#'])"],
  );
  assert.deepEqual(
    missingBackslashSeparators("typed.split(['/', '?', '#']).next()"),
    [".split(['/', '?', '#'])"],
  );
  assert.deepEqual(
    missingBackslashSeparators("let end = rest.find(['/', '\\\\', '?', '#']).unwrap_or(rest.len());"),
    [],
  );
  assert.deepEqual(
    missingBackslashSeparators("after_scheme.split(['/', '?', '#', '\\\\']).next()"),
    [],
  );
  assert.deepEqual(missingBackslashSeparators("text.split(['\\n', '\\r'])"), []);

  assert.equal(trimsLeadingSlashAndBackslash("let rest = rest.trim_start_matches(['/', '\\\\']);"), true);
  assert.equal(trimsLeadingSlashAndBackslash("let rest = rest.trim_start_matches(['/']);"), false);

  const offenders = [];
  for (const dir of AUDITED_DIRS) {
    for (const path of rust(dir)) {
      for (const hit of missingBackslashSeparators(production(read(path)))) {
        offenders.push(`${path}: ${hit}`);
      }
    }
  }
  assert.deepEqual(offenders, []);

  const siteOf = functionBody(production(read("crates/browsing/src/adaptive_dark.rs")), "site_of");
  assert.ok(siteOf, "crates/browsing/src/adaptive_dark.rs must define site_of");
  assert.equal(
    trimsLeadingSlashAndBackslash(siteOf),
    true,
    "adaptive_dark::site_of must trim leading '/' and '\\\\' separators before locating the host terminator",
  );
});
