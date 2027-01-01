import assert from "node:assert/strict";
import { test } from "node:test";
import { functionBody, production, read } from "../../../scripts/lib/gpui-source.mjs";

const badCertCodes = (source) => {
  const body = functionBody(production(source), "net_error_name");
  assert.ok(body, "net_error_name must exist in crates/webkit/src/page_text.rs");
  const arms = [...body.matchAll(/=>\s*"([^"\n]+)"/g)];
  const arrows = body.match(/=>/g)?.length ?? 0;
  assert.ok(arms.length > 0 && arms.length === arrows, "every net_error_name arm returns a literal code");
  return arms.map(([, code]) => code).filter((code) => !code.startsWith("NET::ERR_"));
};

test("WebKit certificate interstitial error codes keep the NET::ERR_ prefix (#20563)", () => {
  assert.deepEqual(
    badCertCodes('fn net_error_name(primary: &str) -> &\'static str { match primary { "nameMismatch" => "ERR_CERT_COMMON_NAME_INVALID", _ => "NET::ERR_CERT_INVALID" } }'),
    ["ERR_CERT_COMMON_NAME_INVALID"],
  );
  assert.deepEqual(
    badCertCodes('fn net_error_name(primary: &str) -> &\'static str { match primary { "nameMismatch" => "NET::ERR_CERT_COMMON_NAME_INVALID", _ => "NET::ERR_CERT_INVALID" } }'),
    [],
  );
  assert.deepEqual(badCertCodes(read("crates/webkit/src/page_text.rs")), []);
});
