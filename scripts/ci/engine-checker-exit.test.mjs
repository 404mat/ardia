import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { ended } from "../lib/ended.mjs";
import { STUCK } from "../lib/stuck.mjs";
import { jobs, readYaml, workflows } from "./workflows.mjs";

const { run } = workflows.engine.jobs.series.steps.find((step) => step.name === "Checker tests");
const LOGS = 'glob.glob(os.environ["RUNNER_TEMP"] + "/checker-tests.*")[0]';

function runChecker(t, bodies, { cpus = 4, prelude = "" } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "engine-checker-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const bin = join(dir, "bin");
  const tests = join(dir, "engine/scripts/tests");
  mkdirSync(bin);
  mkdirSync(tests, { recursive: true });
  writeFileSync(join(bin, "nproc"), `#!/bin/sh\necho ${cpus}\n`);
  chmodSync(join(bin, "nproc"), 0o755);
  for (const [name, body] of Object.entries(bodies)) {
    const lines = body.split("\n").map((line) => `        ${line}\n`).join("");
    writeFileSync(join(tests, `test_${name}.py`), `import glob, os, signal, subprocess, time, unittest\n\n\nclass Lane(unittest.TestCase):\n    def test_lane(self):\n${lines}`);
  }
  const script = join(dir, "step.sh");
  writeFileSync(script, prelude + run);
  const result = spawnSync("bash", ["--noprofile", "--norc", "-e", script], {
    cwd: dir,
    encoding: "utf8",
    timeout: STUCK,
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, RUNNER_TEMP: dir, PYTHONDONTWRITEBYTECODE: "1" },
  });
  const read = (name) => (existsSync(join(dir, name)) ? readFileSync(join(dir, name), "utf8") : "");
  return { ...result, read };
}

const waitFor = (path) => `while not os.path.exists(${path}):\n    assert os.path.isdir(os.environ["RUNNER_TEMP"])\n    time.sleep(0.05)`;
const mark = (name) => `os.environ["RUNNER_TEMP"] + "/${name}"`;

test("the parent shell's wait is the only source of a checker test's exit code", () => {
  assert.deepEqual(run.match(/\bwait\b.*/g), ['wait "${pids[$i]}" || rc=$?'], "wait -n could take an exit code before the loop reads it");
  assert.deepEqual(run.match(/\brc=.*/g), ["rc=0", "rc=$?"]);
  assert.match(run, /^lane_timeout=300$/m);
  assert.match(run, /^ {2}timeout -s KILL "\$lane_timeout" python3 -m unittest "\$file" -v > "\$logs\/\$name\.txt" 2>&1 &\n {2}names\+=\("\$name"\)\n {2}pids\+=\("\$!"\)$/m);
});

test("a failing checker test can't pass, whatever it or another one leaves beside the logs", (t) => {
  const forge = (name) => `for end in ("rc", "status", "exit"):\n    path = ${LOGS} + "/test_${name}.py." + end\n    open(path, "w").write("0\\n")\n    os.chmod(path, 0o444)`;
  const { status, stdout, stderr } = runChecker(t, {
    forger: `${forge("victim")}\nopen(${mark("forged")}, "w").close()`,
    own: `${forge("own")}\nos._exit(4)`,
    victim: `${waitFor(mark("forged"))}\nos._exit(3)`,
  });
  assert.equal(status, 1, stdout + stderr);
  assert.match(stdout, /^::group::test_forger\.py \(exit 0\)$/m);
  assert.match(stdout, /^::error::test_own\.py failed with exit 4$/m);
  assert.match(stdout, /^::error::test_victim\.py failed with exit 3$/m);
});

test("a failed checker test shows its log, and the others still finish", (t) => {
  const { status, stdout } = runChecker(t, { bad: 'self.fail("broken here")', good: 'print("fine here")' });
  assert.equal(status, 1);
  assert.match(stdout, /^::group::test_bad\.py \(exit 1\)\n[\s\S]*broken here[\s\S]*?^::endgroup::\n::error::test_bad\.py failed with exit 1\n::group::test_good\.py \(exit 0\)\n[\s\S]*fine here/m);
  assert.equal(runChecker(t, { good: "pass", fine: "pass" }).status, 0);
});

test("every exit code survives until it is read, however early its test ended", (t) => {
  const codes = Array.from({ length: 9 }, (_, index) => (index % 4 === 0 ? 0 : index + 10));
  const { status, stdout } = runChecker(t, Object.fromEntries(codes.map((code, index) => [`lane${index}`, `os._exit(${code})`])), { cpus: 2 });
  assert.equal(status, 1);
  assert.deepEqual([...stdout.matchAll(/^::group::test_lane\d\.py \(exit (\d+)\)$/gm)].map(([, code]) => Number(code)), codes);
});

test("checker tests run at the same time, but never more than the runner has processors", (t) => {
  const meet = (own, other) => `events = open(${mark("events")}, "a", buffering=1)\nevents.write("start\\n")\nopen(${mark(own)}, "w").close()\n${waitFor(mark(other))}\nevents.write("end\\n")`;
  const { status, stdout, stderr, read } = runChecker(t, { a: meet("a", "b"), b: meet("b", "a"), c: meet("c", "d"), d: meet("d", "c") }, { cpus: 2 });
  assert.equal(status, 0, stdout + stderr);
  let running = 0;
  const most = Math.max(...read("events").trim().split("\n").map((event) => (running += event === "start" ? 1 : -1)));
  assert.equal(most, 2);
});

test("a hung checker test is stopped with its children, even one that ignores SIGTERM, and fails the step, and the rest are still reported", async (t) => {
  const { status, stdout, read } = runChecker(t, {
    hung: `child = subprocess.Popen(["sleep", "900"], preexec_fn=lambda: signal.signal(signal.SIGTERM, signal.SIG_IGN))\nopen(${mark("child")}, "w").write(str(child.pid))\nprint("hung here", flush=True)\nos.kill(os.getppid(), signal.SIGALRM)\nchild.wait()`,
    late: "pass",
  }, { cpus: 1 });
  assert.equal(status, 1);
  assert.match(stdout, /^::group::test_hung\.py \(exit 137\)\n(?:(?!::endgroup::).*\n)*hung here$/m);
  assert.match(stdout, /^::group::test_late\.py \(exit 0\)$/m);
  assert.ok(await ended(Number(read("child"))), "the hung test's child still runs");
});

test("with no free processor the step fails and still reports what started", (t) => {
  const { status, stdout } = runChecker(t, { a: "os._exit(3)", b: "pass" }, {
    prelude: 'jobs() { [ ${#pids[@]} -eq 0 ] || seq 9; }\nsleep() { SECONDS=$((SECONDS + 1000)); }\n',
  });
  assert.equal(status, 1);
  assert.match(stdout, /^::error::No checker test ended in time, so test_b\.py and the ones after it did not start\n::group::test_a\.py \(exit 3\)$/m);
  assert.doesNotMatch(stdout, /::group::test_b/);
});

function readBack(script) {
  const codes = new Set(["?", ...[...script.matchAll(/\b(\w+)=\$\?/g)].map(([, name]) => name)]);
  const bare = (path) => path.replace(/["']/g, "");
  const written = [...script.matchAll(/\b(?:echo|printf(?: +(?:"[^"\n]*"|'[^'\n]*'))?) +"?\$\{?(\?|\w+)\}?"? *>\|? *("[^"\n]+"|[^\s;&|)]+)/g)].filter(([, name]) => codes.has(name)).map(([, , path]) => bare(path));
  const read = [...script.matchAll(/(?:\bcat +|(?<!<)< *)("[^"\n]+"|[^\s;&|)<(]+)/g)].map(([, path]) => bare(path));
  return written.filter((path) => read.includes(path));
}

test("no workflow or action step takes an exit code back from a file it wrote", () => {
  const actions = new URL("../../.github/actions/", import.meta.url);
  const steps = [
    ...jobs.flatMap(({ name, id, job }) => (job.steps ?? []).map((step) => ({ where: `${name}.yml ${id}`, step }))),
    ...readdirSync(actions).filter((name) => existsSync(new URL(`${name}/action.yml`, actions))).flatMap((name) => (readYaml(`../actions/${name}/action.yml`).runs.steps ?? []).map((step) => ({ where: `actions/${name}`, step }))),
  ].filter(({ step }) => step.run);
  assert.ok(steps.some(({ step }) => step.run === run) && steps.some(({ where }) => where === "actions/checks"));
  assert.deepEqual(steps.filter(({ step }) => readBack(step.run).length).map(({ where, step }) => `${where}: ${step.name ?? step.id}`), [], "keep the job's pid and wait for it: any test in the step can write the file");
});

test("the read-back rule rejects each way to do it and allows logs and codes that are only written", () => {
  for (const bad of [
    'a || rc=$?\necho "$rc" > "$logs/$name.rc"\nrc=$(cat "$logs/$name.rc" 2>/dev/null || echo unknown)',
    "(a; echo $? >$dir/a.status) &\nwait\nread -r code <\"$dir/a.status\"",
    "a || status=$?\nprintf '%s\\n' \"${status}\" > out\n[ \"$(< out)\" = 0 ]",
  ]) assert.equal(readBack(bad).length, 1, bad);
  for (const good of [
    'a >"$log" 2>&1 || rc=$?\ncat "$log"\nexit "$rc"',
    'a || rc=$?\necho "$rc" > "$dir/status"',
    'echo "$elapsed" > "$dir/elapsed"\ncat "$dir/elapsed"',
  ]) assert.deepEqual(readBack(good), [], good);
});
