import assert from "node:assert/strict";
import { test } from "node:test";
import { read } from "../../../scripts/lib/gpui-source.mjs";

const RUST_TRACE = "crates/app/src/control_ops/trace.rs";
const CLI_PERF = "plugins/cli/ts/src/browse/capture/perf.ts";

const rustThresholds = (source) => {
  const entries = [...source.matchAll(/\bconst ([A-Z]{3,4}): \(f64, f64\) = \(([\d.]+),\s*([\d.]+)\);/g)];
  assert.ok(entries.length >= 6, `${RUST_TRACE}: expected at least 6 metric threshold constants, found ${entries.length}`);
  const out = {};
  for (const [, name, good, poor] of entries) {
    assert.equal(Object.hasOwn(out, name), false, `${RUST_TRACE} declares ${name} twice`);
    out[name] = [Number(good), Number(poor)];
  }
  return out;
};

const cliThresholds = (source) => {
  const block = /\bconst THRESHOLDS[^=]*=\s*\{([\s\S]*?)\n\};/.exec(source);
  assert.ok(block, `${CLI_PERF} no longer declares THRESHOLDS`);
  const entries = [...block[1].matchAll(/\b([A-Z]{3,4}):\s*\[([\d.]+),\s*([\d.]+)\]/g)];
  assert.ok(entries.length >= 6, `${CLI_PERF}: expected at least 6 entries in THRESHOLDS, found ${entries.length}`);
  const out = {};
  for (const [, name, good, poor] of entries) {
    assert.equal(Object.hasOwn(out, name), false, `${CLI_PERF} lists ${name} twice in THRESHOLDS`);
    const pair = [Number(good), Number(poor)];
    assert.ok(Number.isFinite(pair[0]) && Number.isFinite(pair[1]) && pair[0] > 0 && pair[0] < pair[1], `${CLI_PERF}: invalid THRESHOLDS entry for ${name}`);
    out[name] = pair;
  }
  return out;
};

const labelsIn = (source, pattern, entryPattern, minCount, description) => {
  const block = pattern.exec(source);
  assert.ok(block, `${CLI_PERF} no longer declares ${description}`);
  const labels = [...block[1].matchAll(entryPattern)].map((match) => match[1]);
  assert.ok(labels.length >= minCount, `${CLI_PERF}: expected at least ${minCount} labels in ${description}, found ${labels.length}`);
  return labels;
};

test("CLI performance thresholds match desktop trace.rs and cover every rated metric (#20418)", () => {
  const rust = rustThresholds(read(RUST_TRACE));
  const cliSource = read(CLI_PERF);
  const cli = cliThresholds(cliSource);
  assert.deepEqual(cli, rust, `THRESHOLDS in ${CLI_PERF} must match the metric threshold constants in ${RUST_TRACE}`);
  const fieldLabels = labelsIn(cliSource, /\bconst FIELD_METRICS[^=]*=\s*\[([\s\S]*?)\n\];/, /\[\s*"[^"]+"\s*,\s*"([A-Z]+)"\s*,\s*"[^"]*"\s*\]/g, 5, "FIELD_METRICS");
  const cruxLabels = labelsIn(cliSource, /\bconst names[^=]*=\s*\[([\s\S]*?)\n\s*\];/, /\[\s*"[^"]+"\s*,\s*"([A-Z]+)"\s*,\s*"[^"]*"\s*\]/g, 4, "cruxLines names");
  const perfLabels = labelsIn(cliSource, /\bconst PERF_METRICS[^=]*=\s*\[([\s\S]*?)\n\];/, /\[\s*"[^"]+"\s*,\s*"([A-Z]+)"\s*\]/g, 6, "PERF_METRICS");
  for (const label of [...fieldLabels, ...cruxLabels, ...perfLabels]) {
    assert.ok(Object.hasOwn(cli, label), `${CLI_PERF} rates ${label} without an entry in THRESHOLDS`);
  }
  assert.match(cliSource, /Object\.hasOwn\(\s*THRESHOLDS\s*,/, `${CLI_PERF} guards THRESHOLDS lookups with Object.hasOwn`);
});
