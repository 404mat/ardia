import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { workflows } from "./workflows.mjs";

const { publish, "perf-gate": perf, ...others } = workflows.release.jobs;
const platforms = ["macos", "linux", "windows"];
const results = ["success", "failure", "cancelled", "skipped"];
const downloads = (job) => job.steps.filter(({ uses }) => uses?.startsWith("actions/download-artifact@")).map((step) => step.with.name);

const expression = publish.if.trim().replace(/^\$\{\{([\s\S]*)\}\}$/, "$1").replace(/\bneeds\.([\w-]+)\./g, 'needs["$1"].');
const evaluate = new Function("needs", "inputs", "cancelled", `return Boolean(${expression});`);
const publishes = (changed = {}, inputs = {}, cancelled = false) => {
  const needs = Object.fromEntries(publish.needs.map((name) => [name, { result: changed[name] ?? "success", outputs: { tag_sha: "" } }]));
  return evaluate(needs, { from_run: "", dry_run: false, skip_perf: false, ...inputs }, () => cancelled);
};

const mac = workflows["_os-macos"];
const { "perf-round": round, "perf-verdict": verdict, "perf-gate-stable": stable } = mac.jobs;
const timed = [round, stable];
const named = (job, name) => job.steps.find((step) => step.name === name);
const starts = (job, inputs, needs = {}, cancelled = false) => {
  const text = job.if.replace(/^\$\{\{([\s\S]*)\}\}$/, "$1").replace(/\bneeds\.([\w-]+)\./g, 'needs["$1"].');
  return Boolean(new Function("needs", "inputs", "cancelled", "contains", `return ${text};`)(needs, inputs, () => cancelled, (text, part) => text.includes(part)));
};

test("the timed jobs start from the unsigned build, beside signing, on GitHub's Macs and without a secret", () => {
  for (const job of timed) {
    assert.equal(job.needs, "build");
    assert.equal(job["runs-on"], "macos-26");
    assert.deepEqual(job.permissions, { contents: "read" });
    assert.deepEqual(downloads(job), ["unsigned-macos-arm64"]);
    assert.equal(job["continue-on-error"], undefined);
    assert.doesNotMatch(JSON.stringify(job), /secrets\.|signing\.sh/);
  }
  assert.doesNotMatch(JSON.stringify(verdict), /secrets\./);
  for (const id of ["sign", "ux", "test"]) assert.doesNotMatch(JSON.stringify(mac.jobs[id].needs), /perf/);
});

test("a nightly times two rounds on two Macs, a stable runs the stable gate, and skip_perf or CI runs neither", () => {
  const nightly = { mode: "release", version: "0.2.54-nightly.2", skip_perf: false };
  const picks = (inputs) => [starts(round, inputs), starts(stable, inputs)];
  assert.deepEqual(picks(nightly), [true, false]);
  assert.deepEqual(picks({ ...nightly, version: "0.2.54" }), [false, true]);
  for (const version of ["0.2.54-nightly.2", "0.2.54", ""]) {
    assert.deepEqual(picks({ ...nightly, version, skip_perf: true }), [false, false]);
    assert.deepEqual(picks({ ...nightly, version, mode: "ci" }), [false, false]);
  }
  assert.deepEqual(round.strategy, { "fail-fast": false, matrix: { round: [1, 2] } });
  assert.match(named(round, "Time one round against the previous nightly").run, /quick-gate\.sh "\$PWD\/\$APP" --only-round "\$ROUND" --out "\$out"$/m);
  assert.match(named(stable, "Compare against the previous stable").run, /stable-gate\.sh "\$PWD\/\$APP" --out "\$out"\necho "gate=pass" >> "\$GITHUB_OUTPUT"$/);
});

test("the candidate gets the published app's contents and entitlements before it is timed", () => {
  const name = "Give the candidate the published app's contents and entitlements";
  for (const job of timed) {
    assert.equal(job.env.APP, `${job.env.DIST}/Ardia.xcarchive/Products/Applications/Ardia.app`);
    const [unpack, shape, gate] = ["Unpack and validate the unsigned archive", name].map((step) => job.steps.indexOf(named(job, step))).concat(job.steps.findIndex(({ id }) => id === "perf"));
    assert.ok(unpack > 0 && shape === unpack + 1 && gate === shape + 1);
    assert.equal(job.steps[unpack].run, named(mac.jobs.ux, "Unpack and validate the unsigned archive").run);
    assert.deepEqual(job.steps[shape].run.split("\n"), [
      'bash scripts/release/prepare-export.sh "$RUNNER_TEMP/export" "$APP" -',
      'codesign --force --deep --sign - "$APP"',
      'codesign --force --sign - --entitlements crates/app/resources/release/Ardia.entitlements "$APP"',
      'codesign --verify --deep --strict "$APP"',
    ], "native-bench can't add its entitlements to an app that has none");
  }
});

test("the verdict judges both rounds after a failed one too, and every log is kept", () => {
  assert.equal(verdict.needs, "perf-round");
  assert.equal(verdict["runs-on"], "ubuntu-24.04");
  for (const [result, expected] of [["success", true], ["failure", true], ["cancelled", true], ["skipped", false]]) assert.equal(starts(verdict, {}, { "perf-round": { result } }), expected, result);
  assert.equal(starts(verdict, {}, { "perf-round": { result: "success" } }, true), false);
  assert.match(named(verdict, "Judge both rounds").run, /quick-gate\.sh --verdict "\$out\/perf-gate-round-1\/round1" "\$out\/perf-gate-round-2\/round2" --out "\$out"\nfi\necho "gate=pass" >> "\$GITHUB_OUTPUT"$/);
  assert.equal(verdict.steps.find(({ uses }) => uses?.startsWith("actions/download-artifact@")).with.pattern, "perf-gate-round-*");
  const uploads = [round, verdict, stable].map((job) => job.steps.at(-1));
  assert.deepEqual(uploads.map((step) => step.with.name), ["perf-gate-round-${{ matrix.round }}", "perf-gate-logs", "perf-gate-logs"]);
  for (const step of uploads) assert.match(step.if, /^always\(\)/);
  for (const { steps } of timed) for (const kind of ["log", "json", "md", "txt"]) assert.ok(steps.at(-1).with.path.includes(`\${{ steps.perf.outputs.out }}/**/*.${kind}\n`), kind);
});

const GATE = "scripts/perf/desktop/quick-gate.sh";
const SPLIT_GATE = `#!/usr/bin/env bash
echo "$*" >> "$CALLS"
out="" round="" judged=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out) out=$2; shift 2 ;;
    --only-round) round=$2; shift 2 ;;
    --verdict) judged=1; shift 3 ;;
    *) shift ;;
  esac
done
[ -z "$judged" ] || exit "$VERDICT"
mkdir -p "$out/round$round"
`;
const WHOLE_GATE = `#!/usr/bin/env bash
echo "$*" >> "$CALLS"
[ $# = 3 ] && [ "$2" = --out ] || exit 64
mkdir -p "$3/round1" "$3/round2"
exit "$VERDICT"
`;
const JUDGE = `import { appendFileSync, existsSync } from "node:fs";
const rounds = process.argv.slice(-2);
appendFileSync(process.env.CALLS, "gate-verdict " + process.argv.slice(2).join(" ") + "\\n");
process.exitCode = rounds.every((dir) => existsSync(dir)) ? Number(process.env.VERDICT) : 2;
`;

function releaseWith(gate, exit, { lost = [] } = {}) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), "perf-lanes-")));
  try {
    for (const [file, text] of [[GATE, gate], ["scripts/perf/desktop/gate-verdict.mjs", JUDGE]]) {
      mkdirSync(dirname(join(dir, file)), { recursive: true });
      writeFileSync(join(dir, file), text);
      chmodSync(join(dir, file), 0o755);
    }
    const calls = join(dir, "calls");
    const run = (job, name, home, env = {}) => {
      const output = join(home, "output");
      mkdirSync(home, { recursive: true });
      writeFileSync(output, "");
      const { status } = spawnSync("bash", ["-e", "-c", named(job, name).run], { cwd: dir, encoding: "utf8", env: { ...process.env, HOME: home, RUNNER_TEMP: home, GITHUB_OUTPUT: output, APP: "Ardia.app", CALLS: calls, VERDICT: String(exit), ...env } });
      return { status, output: readFileSync(output, "utf8") };
    };
    const judging = join(dir, "judging");
    const rounds = round.strategy.matrix.round.map((ROUND) => {
      const home = join(dir, `mac${ROUND}`);
      const { status } = run(round, "Time one round against the previous nightly", home, { ROUND: String(ROUND) });
      const made = join(home, "ardia-scratch/pg");
      if (existsSync(made) && !lost.includes(ROUND)) cpSync(made, join(judging, "perf-gate", `perf-gate-round-${ROUND}`), { recursive: true });
      return status;
    });
    const judged = run(verdict, "Judge both rounds", judging);
    return { rounds, judged: judged.status, passed: judged.output.includes("gate=pass\n"), calls: readFileSync(calls, "utf8").replaceAll(dir, "").trim().split("\n") };
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
}

test("a commit whose quick-gate.sh can split its rounds times one on each Mac and judges them together", () => {
  const { calls, ...result } = releaseWith(SPLIT_GATE, 0);
  assert.deepEqual(result, { rounds: [0, 0], judged: 0, passed: true });
  assert.deepEqual(calls, [
    "/Ardia.app --only-round 1 --out /mac1/ardia-scratch/pg",
    "/Ardia.app --only-round 2 --out /mac2/ardia-scratch/pg",
    "--verdict /judging/perf-gate/perf-gate-round-1/round1 /judging/perf-gate/perf-gate-round-2/round2 --out /judging/perf-gate",
  ]);
  const { calls: failed, ...failure } = releaseWith(SPLIT_GATE, 1);
  assert.deepEqual(failure, { rounds: [0, 0], judged: 1, passed: false });
  assert.equal(failed.length, 3);
});

test("an older commit's quick-gate.sh times both rounds on one Mac, and its verdict still decides", () => {
  const { calls, ...result } = releaseWith(WHOLE_GATE, 0);
  assert.deepEqual(result, { rounds: [0, 0], judged: 0, passed: true });
  assert.deepEqual(calls, [
    "/Ardia.app --out /mac1/ardia-scratch/pg",
    "gate-verdict --quick --control control --candidate candidate --json /judging/perf-gate/verdict.json /judging/perf-gate/perf-gate-round-1/round1 /judging/perf-gate/perf-gate-round-1/round2",
  ]);
  for (const [exit, lost] of [[1, []], [2, []], [0, [1]], [0, [2]]]) {
    const { rounds, judged, passed } = releaseWith(WHOLE_GATE, exit, { lost });
    assert.deepEqual([rounds, passed], [[exit, 0], false], JSON.stringify({ exit, lost }));
    assert.notEqual(judged, 0, JSON.stringify({ exit, lost }));
  }
});

test("perf-gate passes only when the macOS lane says a comparison passed", () => {
  assert.deepEqual(perf.needs, ["generalized-tests", "macos"]);
  assert.doesNotMatch(perf.if, /\b(?:always|failure|cancelled)\(\)/);
  assert.equal(workflows.release.jobs.macos.with.skip_perf, "${{ inputs.skip_perf }}");
  assert.deepEqual(mac.on.workflow_call.inputs.skip_perf, { type: "boolean", default: false });
  assert.equal(mac.on.workflow_call.outputs.perf_gate.value, "${{ jobs.perf-verdict.outputs.gate || jobs.perf-gate-stable.outputs.gate }}");
  assert.equal(verdict.outputs.gate, "${{ steps.verdict.outputs.gate }}");
  assert.equal(stable.outputs.gate, "${{ steps.perf.outputs.gate }}");
  const [step] = perf.steps;
  assert.equal(step.env.PERF_GATE, "${{ needs.macos.outputs.perf_gate }}");
  for (const [PERF_GATE, status] of [["pass", 0], ["", 1], ["fail", 1]]) assert.equal(spawnSync("bash", ["-e", "-c", step.run], { env: { ...process.env, PERF_GATE } }).status, status, PERF_GATE);
});

test("publish waits for every platform and perf-gate, and no other job depends on perf-gate", () => {
  for (const name of ["generalized-tests", ...platforms, "perf-gate"]) assert.ok(publish.needs.includes(name), name);
  for (const [name, job] of Object.entries(others)) assert.ok(![job.needs ?? []].flat().includes("perf-gate"), name);
});

test("publish runs only when all three platforms succeed, whatever perf-gate says", () => {
  for (const dry_run of [true, false]) {
    for (const skip_perf of [true, false]) {
      for (const macos of results) for (const linux of results) for (const windows of results) for (const gate of results) {
        const expected = [macos, linux, windows].every((result) => result === "success") && (gate === "success" || (skip_perf && gate === "skipped"));
        const needs = { macos, linux, windows, "perf-gate": gate };
        assert.equal(publishes(needs, { dry_run, skip_perf }), expected, JSON.stringify({ ...needs, dry_run, skip_perf }));
      }
    }
  }
  assert.equal(publishes({ "generalized-tests": "failure" }), false);
  assert.equal(publishes({}, {}, true), false);
});
