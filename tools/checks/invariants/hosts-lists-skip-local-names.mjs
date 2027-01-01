import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read } from "../../../scripts/lib/gpui-source.mjs";

const REQUIRED_LOCAL_HOSTS = [
  "localhost",
  "localhost.localdomain",
  "local",
  "localhost4",
  "localhost4.localdomain4",
  "localhost6",
  "localhost6.localdomain6",
  "broadcasthost",
  "ip6-localhost",
  "ip6-loopback",
  "ip6-localnet",
  "ip6-mcastprefix",
  "ip6-allnodes",
  "ip6-allrouters",
  "ip6-allhosts",
  "0.0.0.0",
  "127.0.0.1",
  "::1",
  "::",
];

function checkUserFilters(source) {
  const code = production(source);
  const versionMatch = /pub\s+const\s+PARSER_VERSION\s*:\s*&str\s*=\s*"(\d+)";/.exec(code);
  assert.ok(versionMatch && Number(versionMatch[1]) >= 4, "PARSER_VERSION must be >= 4 so pre-#19420 v3 text-keyed caches are invalidated");
  const parseBody = functionBody(code, "parse");
  const hostsAt = parseBody.indexOf("hosts::parse_line(line)");
  const cosmeticAt = parseBody.indexOf("cosmetic_parts(line)");
  assert.ok(hostsAt >= 0, "user_filters::parse must call hosts::parse_line(line)");
  assert.ok(cosmeticAt > hostsAt, "hosts::parse_line(line) must run before cosmetic_parts(line)");
  const hostsBlock = parseBody.slice(hostsAt, cosmeticAt);
  assert.match(hostsBlock, /HostsLine::Skip\s*=>\s*\{\s*\}/, "HostsLine::Skip must not emit rules");
  assert.match(hostsBlock, /\bcontinue;/, "handled hosts lines must continue before network/cosmetic parsing");
  assert.doesNotMatch(hostsBlock.slice(hostsBlock.indexOf("HostsLine::Skip"), hostsBlock.indexOf("HostsLine::Hosts")), /\bnetwork\s*\(/);
  const networkBody = functionBody(code, "network");
  assert.doesNotMatch(networkBody, /\bhosts_line\s*\(/, "user_filters::network must not bypass hosts::parse_line");
}

function checkHostsModule(source) {
  const code = production(source);
  const tableMatch = /const\s+LOCAL_HOSTS\s*:\s*\[&str;\s*\d+\]\s*=\s*\[([\s\S]*?)\];/.exec(code);
  assert.ok(tableMatch, "hosts.rs must define LOCAL_HOSTS");
  for (const name of REQUIRED_LOCAL_HOSTS) {
    assert.ok(tableMatch[1].includes(`"${name}"`), `LOCAL_HOSTS must include ${name}`);
  }
  const localBody = functionBody(code, "is_local_name");
  assert.match(localBody, /\.trim_end_matches\('\.'\)/, "is_local_name must trim trailing dots");
  assert.match(localBody, /\.ends_with\("\.localhost"\)/, "is_local_name must match .localhost subdomains");
  assert.match(localBody, /\.parse::<IpAddr>\(\)/, "is_local_name must parse IP literals");
  assert.match(localBody, /\.is_loopback\(\)/, "is_local_name must skip loopback IP literals");
  assert.match(localBody, /\.is_unspecified\(\)/, "is_local_name must skip unspecified IP literals");
  const parseBody = functionBody(code, "parse_line");
  assert.match(parseBody, /\.to_ascii_lowercase\(\)/, "parse_line must use to_ascii_lowercase");
  assert.doesNotMatch(parseBody, /\.to_lowercase\(\)/, "parse_line must not use Unicode to_lowercase");
  const localAt = parseBody.indexOf("is_local_name(&lower)");
  const validAt = parseBody.indexOf("is_valid_host(");
  const pushAt = parseBody.indexOf("hosts.push(");
  assert.ok(localAt >= 0 && validAt > localAt && pushAt > localAt, "is_local_name must run before is_valid_host and hosts.push");
  assert.match(parseBody, /\bsaw_token\.then_some\(HostsLine::Skip\)/, "hosts::parse_line must only skip when a host token was seen so spaced IP cosmetic rules fall through");
  assert.doesNotMatch(parseBody, /\bsaw_token\s*\|\|\s*sinkhole\b/, "hosts::parse_line must not swallow IP lines without a host token");
}

function checkSavesRefresh(source) {
  const body = functionBody(production(source), "apply_edit");
  assert.match(body, /\bparsed\s*==\s*b\.user\b/, "apply_edit must compare the full parsed UserFilters");
  assert.doesNotMatch(body, /\bparsed\.digest\s*==\s*b\.user\.digest\b/, "apply_edit must not skip refreshed parses with the same digest");
}

test("My filters hosts parsing skips local entries before network and cosmetic rules (#20325)", () => {
  checkUserFilters(read("crates/content-rules/src/user_filters.rs"));
  checkHostsModule(read("crates/content-rules/src/hosts.rs"));
  checkSavesRefresh(read("crates/webkit/src/content_rules/mac/saves.rs"));
});

test("the hosts-skipping invariant catches regressions in parser, list, order, and cache refresh", () => {
  const userFilters = read("crates/content-rules/src/user_filters.rs");
  const hosts = read("crates/content-rules/src/hosts.rs");
  const saves = read("crates/webkit/src/content_rules/mac/saves.rs");

  const reordered = userFilters
    .replace("if let Some(parsed) = hosts::parse_line(line)", "if let Some(parsed) = hosts::later(line)")
    .replace("if let Some(cosmetic) = cosmetic_parts(line)", "if let Some(cosmetic) = cosmetic_parts(line) { } if let Some(parsed) = hosts::parse_line(line)");
  assert.throws(() => checkUserFilters(reordered), assert.AssertionError);
  assert.throws(() => checkUserFilters(userFilters.replace("HostsLine::Skip => {}", "HostsLine::Skip => { let _ = network(line, &mut strict, &mut strict_allow); }")), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace('"localhost",', "")), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace('"ip6-loopback",', "")), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace("if is_local_name(&lower) {\n            continue;\n        }", "")), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace(".trim_end_matches('.')", "")), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace(".to_ascii_lowercase()", ".to_lowercase()")), assert.AssertionError);
  assert.throws(() => checkUserFilters(userFilters.replace('PARSER_VERSION: &str = "4"', 'PARSER_VERSION: &str = "3"')), assert.AssertionError);
  assert.throws(() => checkHostsModule(hosts.replace("saw_token.then_some(HostsLine::Skip)", "(saw_token || sinkhole).then_some(HostsLine::Skip)")), assert.AssertionError);
  assert.throws(() => checkSavesRefresh(saves.replace("parsed == b.user", "parsed.digest == b.user.digest")), assert.AssertionError);
});
