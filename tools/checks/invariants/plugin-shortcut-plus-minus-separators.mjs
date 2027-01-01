import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read, rust, rustFns } from "../../../scripts/lib/gpui-source.mjs";
import { closingBrace } from "../../../scripts/lib/rust-structure.mjs";

const REQUIRED_SUFFIXES = ['"++"', '"+-"', '"-+"', '"--"'];
const DUAL_SPLIT = /\.split\(\s*\[\s*(?:'\+'\s*,\s*'-'|'-'\s*,\s*'\+')\s*\]\s*\)/;
const DUAL_TRIM_END = /\.trim_end_matches\(\s*\[\s*(?:'\+'\s*,\s*'-'|'-'\s*,\s*'\+')\s*\]\s*\)/;
const UNCHECKED_LEN_MINUS_ONE = /\.split_at\([^)]*\.len\(\)\s*-\s*1\s*\)|\[\s*\.\.[^\]\n]*\.len\(\)\s*-\s*1\s*\]/;
const STANDALONE_PLUS_OR_MINUS = /text\s*==\s*"\+"\s*\|\|\s*text\s*==\s*"-"|text\s*==\s*"-"\s*\|\|\s*text\s*==\s*"\+"/;

function strokeImplBlock(code) {
  const match = /\bimpl\s+Stroke\s*\{/.exec(code);
  assert.ok(match, "plugins.rs must define impl Stroke");
  const open = code.indexOf("{", match.index);
  return code.slice(open, closingBrace(code, open) + 1);
}

function checkStrokeParse(source) {
  const code = production(source);
  const strokeImpl = strokeImplBlock(code);
  const parseBody = functionBody(strokeImpl, "parse");
  assert.ok(parseBody, "impl Stroke must define parse");
  for (const suffix of REQUIRED_SUFFIXES) {
    assert.ok(parseBody.includes(suffix), `Stroke::parse must handle trailing ${suffix}`);
  }
  assert.ok(parseBody.includes(".strip_suffix("), "Stroke::parse must use strip_suffix for trailing plus and minus keys");
  assert.match(parseBody, STANDALONE_PLUS_OR_MINUS, "Stroke::parse must keep standalone + and - keys");
  assert.doesNotMatch(parseBody, DUAL_TRIM_END, "Stroke::parse must not strip repeated + or - separators");
  assert.doesNotMatch(parseBody, UNCHECKED_LEN_MINUS_ONE, "Stroke::parse must not slice at len() - 1");
}

function dualSeparatorViolations(code) {
  const hits = [];
  for (const fn of rustFns(code)) {
    if (fn.test || !DUAL_SPLIT.test(fn.body)) continue;
    if (DUAL_TRIM_END.test(fn.body)) {
      hits.push(`${fn.name}: trim_end_matches on ['+', '-']`);
    }
    if (UNCHECKED_LEN_MINUS_ONE.test(fn.body)) {
      hits.push(`${fn.name}: unchecked len() - 1 slice`);
    }
    if (fn.body.includes('"++"') || fn.body.includes('"+-"')) {
      const missing = REQUIRED_SUFFIXES.filter((suffix) => !fn.body.includes(suffix));
      if (missing.length > 0) {
        hits.push(`${fn.name}: missing suffixes ${missing.join(", ")}`);
      }
    }
  }
  return hits;
}

function mutate(source, target, replacement) {
  assert.ok(source.includes(target), `mutation target missing: ${target}`);
  return source.replace(target, replacement);
}

test("plugin shortcut parser handles ++, +-, -+, and -- via strip_suffix without unchecked slicing (#20578)", () => {
  const plugins = read("crates/ui/src/keybindings/plugins.rs");
  checkStrokeParse(plugins);
  const offenders = rust("crates").flatMap((path) =>
    dualSeparatorViolations(production(read(path))).map((hit) => `${path}: ${hit}`),
  );
  assert.deepEqual(offenders, []);
});

test("plugin shortcut separator invariant catches missing suffixes, trim_end_matches, and byte slicing", () => {
  const plugins = read("crates/ui/src/keybindings/plugins.rs");
  const fixedSuffixes = '[("++", "+"), ("+-", "-"), ("-+", "+"), ("--", "-")]';
  const fixedTail = "head.split(['+', '-']).chain([tail]).collect()";
  const prefixBranch = `let parts: Vec<&str> = if let Some((head, tail)) =
            [("++", "+"), ("+-", "-"), ("-+", "+"), ("--", "-")]
                .into_iter()
                .find_map(|(suffix, key)| text.strip_suffix(suffix).map(|head| (head, key)))
        {
            head.split(['+', '-']).chain([tail]).collect()`;
  const oldBranch = `let parts: Vec<&str> = if text.len() > 1 && (text.ends_with("++") || text.ends_with("+-")) {
            let (head, tail) = text.split_at(text.len() - 1);
            let mut parts: Vec<&str> = head
                .trim_end_matches(['+', '-'])
                .split(['+', '-'])
                .collect();
            parts.push(tail);
            parts`;
  const pr20594Branch = `let parts: Vec<&str> = if ["++", "+-", "-+", "--"].iter().any(|e| text.ends_with(e)) {
            let (head, tail) = text.split_at(text.len() - 1);
            let mut parts: Vec<&str> = head[..head.len() - 1].split(['+', '-']).collect();
            parts.push(tail);
            parts`;

  for (const [mutated, expected] of [
    [mutate(plugins, prefixBranch, oldBranch), /must handle trailing "-\+"/],
    [mutate(plugins, prefixBranch, pr20594Branch), /must use strip_suffix/],
    [
      mutate(plugins, fixedSuffixes, '[("++", "+"), ("+-", "-"), ("--", "-")]'),
      /must handle trailing "-\+"/,
    ],
    [
      mutate(plugins, fixedSuffixes, '[("++", "+"), ("+-", "-"), ("-+", "+")]'),
      /must handle trailing "--"/,
    ],
    [
      mutate(plugins, fixedTail, "head.trim_end_matches(['+', '-']).split(['+', '-']).chain([tail]).collect()"),
      /must not strip repeated \+ or - separators/,
    ],
    [
      mutate(plugins, fixedTail, "text.split_at(text.len() - 1).0.split(['+', '-']).chain([tail]).collect()"),
      /must not slice at len\(\) - 1/,
    ],
  ]) {
    assert.throws(() => checkStrokeParse(mutated), expected);
  }

  assert.equal(
    dualSeparatorViolations(
      'fn bad_suffix(text: &str) { if text.ends_with("++") || text.ends_with("+-") { let _ = text.split([\'+\', \'-\']); } }',
    ).length,
    1,
  );
  assert.equal(
    dualSeparatorViolations(
      "fn bad_trim(text: &str) { let _ = text.trim_end_matches(['+', '-']).split(['+', '-']); }",
    ).length,
    1,
  );
  assert.equal(
    dualSeparatorViolations(
      "fn bad_split_at(text: &str) { let (h, _) = text.split_at(text.len() - 1); let _ = h.split(['+', '-']); }",
    ).length,
    1,
  );
  assert.equal(
    dualSeparatorViolations(
      "fn bad_index(head: &str) { let _ = head[..head.len() - 1].split(['+', '-']); }",
    ).length,
    1,
  );
  assert.deepEqual(
    dualSeparatorViolations(
      'fn single_sep(text: &str) { if let Some(h) = text.strip_suffix("++") { let _ = h.split(\'+\'); } }',
    ),
    [],
  );
  assert.deepEqual(
    dualSeparatorViolations(
      "fn rfind_only(rest: &str) { if let Some(at) = rest.rfind(['+', '-']) { let _ = &rest[..rest.len() - 1]; let _ = at; } }",
    ),
    [],
  );
});
