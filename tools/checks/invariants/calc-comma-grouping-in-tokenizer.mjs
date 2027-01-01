import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read } from "../../../scripts/lib/gpui-source.mjs";

const REQUIRED_MULTI_ARG_FUNCTIONS = ["log", "min", "max", "pow"];

function checkCalcTokenizer(source) {
  const code = production(source);
  assert.doesNotMatch(code, /\bwithout_thousands\b/, "calc.rs must not define or call without_thousands");
  assert.doesNotMatch(code, /\bcalls_function\b/, "calc.rs must not define or call calls_function");

  const tableMatch = /const\s+MULTI_ARG_FUNCTIONS\s*:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/.exec(code);
  assert.ok(tableMatch, "calc.rs must define MULTI_ARG_FUNCTIONS");
  for (const name of REQUIRED_MULTI_ARG_FUNCTIONS) {
    assert.ok(tableMatch[1].includes(`"${name}"`), `MULTI_ARG_FUNCTIONS must include ${name}`);
  }

  assert.match(
    code,
    /fn\s+number_len\(\s*text:\s*&str,\s*allow_grouping:\s*bool\s*\)/,
    "number_len must take allow_grouping: bool",
  );
  const numberLenBody = functionBody(code, "number_len");
  assert.ok(numberLenBody, "calc.rs must define number_len");
  assert.match(numberLenBody, /\ballow_grouping\b/, "number_len must gate grouping on allow_grouping");
  assert.match(numberLenBody, /\(1\.\.=3\)\.contains\(&at\)/, "number_len must restrict leading integer group to 1..=3 digits");
  assert.match(
    numberLenBody,
    /bytes\.first\(\)\s*!=\s*Some\(&b'0'\)|bytes\[0\]\s*!=\s*b'0'/,
    "number_len must reject leading-zero thousands grouping",
  );
  const groupingMatch = /while\s+bytes\.get\(at\)\s*==\s*Some\(&b','\)\s*&&\s*digits\(at\s*\+\s*1\)\s*==\s*3/.exec(numberLenBody);
  assert.ok(groupingMatch, "number_len must scan comma-separated groups of three digits");
  const decimalAt = numberLenBody.indexOf("bytes.get(at) == Some(&b'.')");
  const exponentAt = numberLenBody.search(/b'e'\s*\|\s*b'E'/);
  assert.ok(decimalAt > groupingMatch.index, "thousands grouping must run before decimal scanning");
  assert.ok(exponentAt > groupingMatch.index, "thousands grouping must run before exponent scanning");

  const tokenizeBody = functionBody(code, "tokenize");
  assert.ok(tokenizeBody, "calc.rs must define tokenize");
  assert.match(tokenizeBody, /\bargument_lists\b/, "tokenize must track open argument_lists");
  assert.match(
    tokenizeBody,
    /number_len\(\s*rest\s*,\s*argument_lists\.last\(\)\s*!=\s*Some\(&true\)\s*\)/,
    "tokenize must pass argument_lists.last() != Some(&true) to number_len",
  );
  assert.match(tokenizeBody, /\.replace\(\s*','\s*,\s*""\s*\)/, "tokenize must strip grouping commas before parsing");
  assert.match(
    tokenizeBody,
    /MULTI_ARG_FUNCTIONS\.contains\(\s*&id\.as_str\(\)\s*\)/,
    "tokenize must check MULTI_ARG_FUNCTIONS before disabling grouping",
  );
  assert.match(tokenizeBody, /argument_lists\.pop\(\)\?/, "tokenize must pop argument_lists on closing parenthesis");

  const evaluateBody = functionBody(code, "evaluate");
  assert.ok(evaluateBody, "calc.rs must define evaluate");
  assert.match(evaluateBody, /tokenize\(\s*expression\s*\)\?/, "evaluate must pass expression straight to tokenize");
}

test("omnibox calculator handles thousands grouping inside the tokenizer (#20122, #20123, #20124)", () => {
  checkCalcTokenizer(read("crates/omnibox/src/calc.rs"));
});

test("the calc comma-grouping invariant catches pre-pass and tokenizer regressions", () => {
  const calc = read("crates/omnibox/src/calc.rs");

  assert.throws(
    () => checkCalcTokenizer(`${calc}\nfn without_thousands(s: &str) -> &str { s }`),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(`${calc}\nfn calls_function(s: &str) -> bool { !s.is_empty() }`),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace('["log", "min", "max", "pow"]', '["log", "min", "max"]')),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("&& (1..=3).contains(&at)", "")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("&& bytes.first() != Some(&b'0')", "")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("number_len(rest, argument_lists.last() != Some(&true))", "number_len(rest, true)")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("MULTI_ARG_FUNCTIONS.contains(&id.as_str())", "FUNCTIONS.contains(&id.as_str())")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("argument_lists.pop()?;", "argument_lists.pop();")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(calc.replace("tokenize(expression)?", "tokenize(&source)?")),
    assert.AssertionError,
  );
  assert.throws(
    () => checkCalcTokenizer(
      calc.replace(
        "if allow_grouping && (1..=3).contains(&at) && bytes.first() != Some(&b'0') {\n            while bytes.get(at) == Some(&b',') && digits(at + 1) == 3 {\n                at += 4;\n            }\n        }\n        if bytes.get(at) == Some(&b'.') {\n            at += 1 + digits(at + 1);\n        }",
        "if bytes.get(at) == Some(&b'.') {\n            at += 1 + digits(at + 1);\n        }\n        if allow_grouping && (1..=3).contains(&at) && bytes.first() != Some(&b'0') {\n            while bytes.get(at) == Some(&b',') && digits(at + 1) == 3 {\n                at += 4;\n            }\n        }",
      ),
    ),
    assert.AssertionError,
  );
});
