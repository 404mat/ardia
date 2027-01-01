import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, maskLiterals, production, read, rust, rustFns } from "../../../scripts/lib/gpui-source.mjs";

const unguardedHexRadix = (code) => {
  const found = [];
  for (const { name, body } of rustFns(maskLiterals(production(code)))) {
    let prevEnd = 0;
    for (const match of body.matchAll(/\bfrom_str_radix\s*\([^)]*,\s*16\s*\)/g)) {
      if (!/\.is_ascii_hexdigit\s*\(\s*\)/.test(body.slice(prevEnd, match.index))) {
        found.push(name);
      }
      prevEnd = match.index + match[0].length;
    }
  }
  return found;
};

const zenGradientProblems = (code) => {
  const body = functionBody(production(code), "gradient");
  if (!body) return ["missing gradient"];
  const problems = [];
  if (/\bfrom_str_radix\b/.test(body)) problems.push("uses from_str_radix");
  if (!/\.bytes\(\)\.all\([^)]*\.is_ascii_hexdigit\(\s*\)\)/.test(body)) {
    problems.push("missing bytes().all(...is_ascii_hexdigit())");
  }
  return problems;
};

const partitionSiteProblems = (code) => {
  const body = functionBody(production(code), "partition_site");
  if (!body) return ["missing partition_site"];
  const problems = [];
  if (!/\.bytes\(\)\.all\([^)]*\.is_ascii_digit\(\s*\)\)[\s\S]*?\.parse(?:::<[^>]+>)?\(\s*\)/.test(body)) {
    problems.push("missing is_ascii_digit guard before port parse");
  }
  if (!/\.split\(\s*(?:'\.'|"\.")\s*\)\.any\(\s*(?:str::is_empty|\|\w+\|\s*\w+\.is_empty\(\))\s*\)/.test(body)) {
    problems.push("missing empty dot-separated host label check");
  }
  return problems;
};

test("import-readers guards every base-16 from_str_radix call and validates Zen gradient colors and Firefox cookie partitions", () => {
  const sources = rust("crates/import-readers/src");
  assert.ok(sources.length > 0, "expected import-readers Rust sources");
  const unguarded = sources.flatMap((path) => unguardedHexRadix(read(path)).map((fn) => `${path}#${fn}`));
  assert.deepEqual(unguarded, [], "guard from_str_radix(..., 16) with is_ascii_hexdigit()");
  const firefox = read("crates/import-readers/src/firefox.rs");
  assert.match(functionBody(production(firefox), "percent_decoded") ?? "", /is_ascii_hexdigit[\s\S]*from_str_radix\([^)]*,\s*16\s*\)/);
  assert.deepEqual(partitionSiteProblems(firefox), []);
  assert.deepEqual(zenGradientProblems(read("crates/import-readers/src/zen.rs")), []);
});

test("the import-readers strict hex and partition checks reject the old bugs and accept the fixes", () => {
  assert.deepEqual(
    unguardedHexRadix("fn percent_decoded(text: &str) {\n    text.get(1..3).and_then(|h| u8::from_str_radix(h, 16).ok());\n}\n"),
    ["percent_decoded"],
  );
  assert.deepEqual(
    unguardedHexRadix("fn late_guard(h: &str) {\n    let _ = u8::from_str_radix(h, 16);\n    let _ = h.bytes().all(|b| b.is_ascii_hexdigit());\n}\n"),
    ["late_guard"],
  );
  assert.deepEqual(
    unguardedHexRadix("fn gradient(css: &str) -> bool {\n    u32::from_str_radix(&css[1..], 16).is_ok()\n}\n"),
    ["gradient"],
  );
  assert.deepEqual(
    unguardedHexRadix("fn mixed_guards(a: &str, b: &str) {\n    if a.bytes().all(|c| c.is_ascii_hexdigit()) { let _ = u8::from_str_radix(a, 16); }\n    let _ = u8::from_str_radix(b, 16);\n}\n"),
    ["mixed_guards"],
  );
  assert.deepEqual(
    unguardedHexRadix("fn percent_decoded(text: &str) {\n    text.get(1..3).filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit())).and_then(|h| u8::from_str_radix(h, 16).ok());\n}\n"),
    [],
  );

  assert.deepEqual(
    zenGradientProblems("fn gradient(css: &str) -> bool {\n    css.starts_with('#') && css.len() == 7 && u32::from_str_radix(&css[1..], 16).is_ok()\n}\n"),
    ["uses from_str_radix", "missing bytes().all(...is_ascii_hexdigit())"],
  );
  assert.deepEqual(
    zenGradientProblems("fn gradient(css: &str) -> bool {\n    css.starts_with('#') && css.len() == 7 && css[1..].bytes().all(|b| b.is_ascii_hexdigit())\n}\n"),
    [],
  );

  assert.deepEqual(
    partitionSiteProblems([
      "pub fn partition_site(key: &str) -> Option<String> {",
      "    let port: u32 = fields[2].parse().ok()?;",
      "    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();",
      "    if host.is_empty() || host.starts_with('.') || host.ends_with('.') || !host.chars().all(allowed) { return None; }",
      "    Some(host)",
      "}",
    ].join("\n")),
    ["missing is_ascii_digit guard before port parse", "missing empty dot-separated host label check"],
  );
  for (const sep of ["'/'", "'-'"]) {
    assert.deepEqual(
      partitionSiteProblems([
        "pub fn partition_site(key: &str) -> Option<String> {",
        "    if !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().ok()? == 0 { return None; }",
        "    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();",
        `    if host.split(${sep}).any(str::is_empty) || !host.chars().all(allowed) { return None; }`,
        "    Some(host)",
        "}",
      ].join("\n")),
      ["missing empty dot-separated host label check"],
    );
  }
  assert.deepEqual(
    partitionSiteProblems([
      "pub fn partition_site(key: &str) -> Option<String> {",
      "    if !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().ok()? == 0 { return None; }",
      "    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit();",
      "    if host.split('.').any(str::is_empty) || !host.chars().all(allowed) { return None; }",
      "    Some(host)",
      "}",
    ].join("\n")),
    [],
  );
});
