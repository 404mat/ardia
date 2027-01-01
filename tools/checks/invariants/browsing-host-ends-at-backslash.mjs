import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read, rust } from "../../../scripts/lib/gpui-source.mjs";

const missingBackslashSeparators = (source) => {
  const hits = [];
  for (const match of source.matchAll(/\.(?:find|split|split_once)\(\s*\[([^\]]*)\]\s*\)/g)) {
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

test("hand-rolled URL host splits across crates end at backslash (#20250, #20564)", () => {
  assert.deepEqual(
    missingBackslashSeparators("let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());"),
    [".find(['/', '?', '#'])"],
  );
  assert.deepEqual(
    missingBackslashSeparators("typed.split(['/', '?', '#']).next()"),
    [".split(['/', '?', '#'])"],
  );
  assert.deepEqual(
    missingBackslashSeparators("rest.split_once(['/', '?', '#'])"),
    [".split_once(['/', '?', '#'])"],
  );
  assert.deepEqual(
    missingBackslashSeparators("rest.find(['/', '?', '#', ':'])"),
    [".find(['/', '?', '#', ':'])"],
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
  for (const path of rust("crates")) {
    for (const hit of missingBackslashSeparators(production(read(path)))) {
      offenders.push(`${path}: ${hit}`);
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

  const authority = production(read("crates/omnibox/src/url/authority.rs"));
  const trimScheme = functionBody(authority, "trim_scheme_separators");
  assert.ok(trimScheme, "omnibox::url::authority must define trim_scheme_separators");
  assert.equal(trimsLeadingSlashAndBackslash(trimScheme), true);
  const splitAuthority = functionBody(authority, "split_authority");
  assert.ok(splitAuthority, "omnibox::url::authority must define split_authority");
  assert.match(splitAuthority, /'\\\\'/);

  const omniboxUrl = production(read("crates/omnibox/src/url.rs"));
  assert.match(functionBody(omniboxUrl, "host_of") ?? "", /\bsplit_scheme_authority\s*\(/);
  assert.match(
    functionBody(omniboxUrl, "url_for_display") ?? "",
    /\btrim_scheme_separators\s*\(/,
  );

  const unread = production(read("crates/state/src/unread.rs"));
  assert.match(functionBody(unread, "origin_host") ?? "", /\bsplit_scheme_authority\s*\(/);

  const home = production(read("crates/state/src/new_tab_home.rs"));
  assert.match(functionBody(home, "home_address") ?? "", /"\/\?#\\\\"/);

  const desktop = production(read("crates/engine/src/desktop.rs"));
  assert.equal(
    trimsLeadingSlashAndBackslash(functionBody(desktop, "origin_of") ?? ""),
    true,
    "engine::desktop::origin_of must trim leading '/' and '\\\\' separators for special schemes",
  );
});
