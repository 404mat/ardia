import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";
import { chmodSync, existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

const ciStatus = join(dirname(fileURLToPath(import.meta.url)), "ci-status");
const scratch = mkdtempSync(join(tmpdir(), "ci-status-test-"));
test.after(() => rmSync(scratch, { recursive: true, force: true }));
const bin = join(scratch, "bin");
mkdirSync(bin);
writeFileSync(
  join(bin, "gh"),
  `#!/bin/bash
echo "$*" >> "$FAKE_GH_LOG"
[ -n "$FAKE_GH_DOWN" ] && { echo "HTTP 403: API rate limit exceeded" >&2; exit 1; }
case "$*" in
  "api graphql"*) cat "$FAKE_GRAPHQL" ;;
  *"actions/runs?per_page=50") cat "$FAKE_RUNS" ;;
  *"actions/runs/"[0-9]*) last=\${@: -1}; id=\${last##*/}; [ -f "$FAKE_DIR/run-$id.json" ] && cat "$FAKE_DIR/run-$id.json" || exit 1 ;;
  *) exit 1 ;;
esac
`,
);
chmodSync(join(bin, "gh"), 0o755);

const counts = (pairs) => pairs.map(([state, count]) => ({ state, count }));
function pr(number, { state = "PENDING", checks = [["build", "IN_PROGRESS", null]], threads = [] } = {}) {
  const nodes = checks.map(([name, status, conclusion]) => ({ __typename: "CheckRun", name, status, conclusion, detailsUrl: `https://example.invalid/${name}` }));
  const tally = {};
  for (const node of nodes) {
    const key = node.status === "COMPLETED" ? node.conclusion : node.status;
    tally[key] = (tally[key] ?? 0) + 1;
  }
  return {
    number,
    title: `PR ${number}`,
    headRefName: `branch-${number}`,
    headRefOid: `${number}`.padEnd(40, "a"),
    mergeStateStatus: "UNKNOWN",
    updatedAt: "2026-11-30T20:00:00Z",
    statusCheckRollup: { state, contexts: { checkRunCountsByState: counts(Object.entries(tally)), statusContextCountsByState: [], nodes } },
    reviewThreads: { nodes: threads.map((isResolved) => ({ isResolved })) },
  };
}

function fixture(t) {
  const dir = mkdtempSync(join(scratch, "case-"));
  const env = {
    ...process.env,
    PATH: `${bin}:${process.env.PATH}`,
    AC_CI_CACHE: join(dir, "cache"),
    AC_CI_REPO: "example/repo",
    AC_CI_POLL: "1",
    AC_CI_IDLE_EXIT: "4",
    FAKE_DIR: dir,
    FAKE_GH_LOG: join(dir, "gh.log"),
    FAKE_GRAPHQL: join(dir, "graphql.json"),
    FAKE_RUNS: join(dir, "runs.json"),
  };
  const setPrs = (...prs) =>
    writeFileSync(
      env.FAKE_GRAPHQL,
      JSON.stringify({
        data: {
          rateLimit: { cost: 1, remaining: 4999 },
          recent: { nodes: prs },
          repository: Object.fromEntries(prs.map((p) => [`w${p.number}`, p])),
        },
      }),
    );
  const setRuns = (...runs) => writeFileSync(env.FAKE_RUNS, JSON.stringify({ workflow_runs: runs }));
  const run = (args, extra = {}) => spawnSync(ciStatus, args, { env: { ...env, ...extra }, encoding: "utf8", timeout: 60_000 });
  const calls = () => (existsSync(env.FAKE_GH_LOG) ? readFileSync(env.FAKE_GH_LOG, "utf8").split("\n").filter(Boolean) : []);
  t.after(() => rmSync(env.AC_CI_CACHE, { recursive: true, force: true }));
  setPrs(pr(7));
  setRuns({ id: 900, name: "Agent check", path: ".github/workflows/agent-check.yml", display_title: "agent-check x", status: "completed", conclusion: "success", event: "workflow_dispatch", head_branch: "main", html_url: "https://example.invalid/runs/900" });
  return { env, dir, setPrs, setRuns, run, calls };
}

async function until(check, ms, what) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    if (check()) return;
    await new Promise((resolve) => setTimeout(resolve, 50));
  }
  throw new Error(`timed out waiting for ${what}`);
}

const graphqlCalls = (lines) => lines.filter((line) => line.startsWith("api graphql")).length;

test("ten readers at once start one poller, and readers never call GitHub themselves", async (t) => {
  const { env, run, calls } = fixture(t);
  const readers = Array.from({ length: 10 }, () =>
    new Promise((resolve) => {
      const child = spawn(ciStatus, ["7"], { env: { ...env, AC_CI_POLL: "30" }, stdio: ["ignore", "pipe", "pipe"] });
      let out = "";
      child.stdout.on("data", (chunk) => (out += chunk));
      child.on("exit", (code) => resolve({ code, out }));
    }),
  );
  const results = await Promise.all(readers);
  for (const { code, out } of results) {
    assert.equal(code, 0);
    assert.match(out, /^#7 PR 7/);
  }
  const afterReaders = calls();
  assert.ok(graphqlCalls(afterReaders) <= 2, `one poller polls; readers don't (${graphqlCalls(afterReaders)} GraphQL calls)`);
  for (let i = 0; i < 5; i++) assert.equal(run(["7"], { AC_CI_POLL: "30" }).status, 0);
  assert.equal(graphqlCalls(calls()), graphqlCalls(afterReaders), "a fresh cache answers without a GitHub call");
});

test("--wait returns when the PR turns green, and exits 1 when it turns red instead", async (t) => {
  const { env, setPrs, calls } = fixture(t);
  const waiter = spawn(ciStatus, ["--wait", "7", "--until", "green", "--deadline", "30"], { env, stdio: ["ignore", "pipe", "pipe"] });
  const exited = new Promise((resolve) => waiter.on("exit", resolve));
  await until(() => graphqlCalls(calls()) >= 2, 20_000, "the poller to see the pending PR twice");
  setPrs(pr(7, { state: "SUCCESS", checks: [["build", "COMPLETED", "SUCCESS"]] }));
  assert.equal(await exited, 0);
  setPrs(pr(8, { state: "FAILURE", checks: [["build", "COMPLETED", "FAILURE"]] }));
  const red = spawnSync(ciStatus, ["--wait", "8", "--until", "green", "--deadline", "30"], { env, encoding: "utf8", timeout: 60_000 });
  assert.equal(red.status, 1, red.stderr);
  assert.match(red.stdout, /failure\s+build/);
});

test("a cancelled duplicate of a check that also passed isn't a failure; a real failure is", (t) => {
  const { setPrs, run } = fixture(t);
  setPrs(
    pr(7, { state: "FAILURE", checks: [["linked-issue", "COMPLETED", "CANCELLED"], ["linked-issue", "COMPLETED", "SUCCESS"], ["build", "COMPLETED", "SUCCESS"]], threads: [false, true] }),
    pr(8, { state: "FAILURE", checks: [["linked-issue", "COMPLETED", "SUCCESS"], ["clippy", "COMPLETED", "FAILURE"]] }),
  );
  const green = run(["7"]);
  assert.match(green.stdout, /, green, /);
  assert.match(green.stdout, /unresolved threads: 1/);
  assert.match(run(["8"]).stdout, /, red, /);
});

test("a run is read from the cache, and an older one is fetched once it's watched", (t) => {
  const { dir, run, calls } = fixture(t);
  const recent = run(["--run", "900"]);
  assert.equal(recent.status, 0, recent.stderr);
  assert.match(recent.stdout, /run 900 success \.github\/workflows\/agent-check\.yml/);
  writeFileSync(join(dir, "run-123.json"), JSON.stringify({ id: 123, name: "Agent check", path: ".github/workflows/agent-check.yml", status: "in_progress", conclusion: null, display_title: "old" }));
  const older = run(["--run", "123"]);
  assert.equal(older.status, 0, older.stderr);
  assert.match(older.stdout, /run 123 in_progress/);
  writeFileSync(join(dir, "run-123.json"), JSON.stringify({ id: 123, path: ".github/workflows/agent-check.yml", status: "completed", conclusion: "failure", display_title: "old" }));
  const done = run(["--run", "123", "--wait", "--deadline", "30"]);
  assert.equal(done.status, 1, "a run that didn't succeed ends the wait with 1");
  assert.match(done.stdout, /run 123 failure/);
  assert.ok(calls().some((line) => line.endsWith("actions/runs/123")));
});

test("a wait gives up with 124 at its deadline, and an unreachable GitHub answers 2", (t) => {
  const { run } = fixture(t);
  const late = run(["--wait", "7", "--until", "green", "--deadline", "3"]);
  assert.equal(late.status, 124, late.stderr);
  const down = fixture(t);
  const failed = down.run(["7"], { FAKE_GH_DOWN: "1" });
  assert.equal(failed.status, 2);
  assert.match(failed.stderr, /no fresh CI status \(graphql: HTTP 403: API rate limit exceeded; runs: HTTP 403/);
});
