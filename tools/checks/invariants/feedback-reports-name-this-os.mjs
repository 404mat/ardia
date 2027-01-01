import assert from "node:assert/strict";
import { test } from "node:test";
import { formatFeedbackOs } from "../../../apps/dashboard/src/lib/feedback-os.ts";
import { app, files, production, read, rust, ui } from "../../../scripts/lib/gpui-source.mjs";

const HARDCODED_MAC_IN_REPORT = /(?:"[^"\n]*(?:macOS|Apple silicon)[^"\n]*")/;
const HARDCODED_MAC_ISSUE_ROW = /\[\s*["']macOS["']\s*,/;
const HARDCODED_MAC_DASHBOARD = /label="Mac"|`macOS \$\{/;

function reportProductionFindings(sources) {
  return sources.flatMap(([path, text]) => {
    const prod = production(text);
    const match = HARDCODED_MAC_IN_REPORT.exec(prod);
    return match ? [`${path}: ${match[0]}`] : [];
  });
}

test("feedback reports never hardcode macOS in cross-platform report code, issue rows, or dashboard detail (#20468)", () => {
  assert.deepEqual(
    reportProductionFindings([
      ["crates/app/src/report.rs", 'fn f() { let os_version = "macOS".to_owned(); }'],
      ["crates/app/src/report.rs", 'fn f() { format!("Ardia {} · macOS · Apple silicon", v) }'],
      ["crates/app/src/report.rs", 'fn f() { let ok = "OS"; }\n#[cfg(test)]\nmod tests { fn t() { let _ = "macOS 26.1"; } }'],
    ]),
    [
      'crates/app/src/report.rs: "macOS"',
      'crates/app/src/report.rs: "Ardia {} · macOS · Apple silicon"',
    ],
  );
  assert.ok(HARDCODED_MAC_ISSUE_ROW.test('const rows = [["macOS", report.os_version ?? "unknown"]];'));
  assert.ok(!HARDCODED_MAC_ISSUE_ROW.test('const rows = [["OS", report.os_version ?? "unknown"]];'));
  assert.ok(HARDCODED_MAC_DASHBOARD.test('<Fact label="Mac">{r.os ? `macOS ${r.os}` : "–"}</Fact>'));
  assert.ok(HARDCODED_MAC_DASHBOARD.test('<Fact label="OS">{`macOS ${other}`}</Fact>'));
  assert.ok(!HARDCODED_MAC_DASHBOARD.test('<Fact label="OS">{formatFeedbackOs(r.os)}</Fact>'));

  assert.equal(formatFeedbackOs(""), "–");
  assert.equal(formatFeedbackOs("26.1"), "macOS 26.1");
  assert.equal(formatFeedbackOs("macOS 26.1"), "macOS 26.1");
  assert.equal(formatFeedbackOs("Linux (Ubuntu 24.04.1 LTS)"), "Linux (Ubuntu 24.04.1 LTS)");
  assert.equal(formatFeedbackOs("Windows 11 24H2"), "Windows 11 24H2");

  const reportFiles = [
    ...files(`${app}`, (path) => /^crates\/app\/src\/report(?:[/_].*)?\.rs$/.test(path)),
    ...rust(`${ui}/report`),
  ];
  assert.ok(reportFiles.length >= 4, "found feedback report Rust files");
  assert.deepEqual(
    reportProductionFindings(reportFiles.map((path) => [path, read(path)])),
    [],
    "feedback report code must read the host OS from platform adapters and platform_copy instead of hardcoding macOS",
  );

  const service = read("apps/site/server/lib/service.mjs");
  assert.ok(!HARDCODED_MAC_ISSUE_ROW.test(service), "issueFor must label the OS row as OS, not macOS");
  assert.match(service, /\["OS",\s*report\.os_version\s*\?\?\s*"unknown"\]/);

  const detail = read("apps/dashboard/src/routes/_app/feedback/$id.tsx");
  assert.ok(!HARDCODED_MAC_DASHBOARD.test(detail), "feedback detail page must not label the OS fact as Mac or interpolate macOS directly");
  assert.match(detail, /formatFeedbackOs\(r\.os\)/);
});
