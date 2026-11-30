import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { checkAction, checkRepo, checkWorkflow, parseWorkflow, trusted } from "./cache-trust.mjs";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));
const read = (path) => readFileSync(join(ROOT, path), "utf8");

const workflow = (on, job) => `name: T
on:
${on}
jobs:
  build:
${job}
`;
const PR = "  pull_request:\n  push:\n    branches: [main]";

test("no pull request run in this repository can write a cache a trusted run restores", () => {
  assert.deepEqual(checkRepo(ROOT), []);
});

test("the parser sees the saves and sticky disks the rules are about, so the repository check isn't empty", () => {
  const checks = parseWorkflow(read(".github/workflows/checks.yml"));
  const saves = checks.jobs.flatMap((job) => job.steps.filter((step) => step.uses.startsWith("actions/cache/save@")));
  assert.ok(saves.length >= 2, "checks.yml keeps the TSX and Jest caches from pushes");
  assert.ok(saves.every((step) => step.if.includes("github.event_name == 'push'")));
  const engine = parseWorkflow(read(".github/workflows/engine-ci.yml"));
  assert.ok(engine.triggers.has("pull_request"));
  const prTree = engine.jobs.find((job) => job.name === "pr-tree");
  const disk = prTree.steps.find((step) => step.uses.startsWith("useblacksmith/stickydisk@"));
  assert.equal(disk.input("commit"), "false", "a pull request mounts the engine tree without committing it");
  const windows = parseWorkflow(read(".github/workflows/windows.yml"));
  const arm = windows.jobs.find((job) => job.name === "webui-arm64");
  assert.ok(arm.steps.length > 5, "a job that reuses another's steps through a YAML alias is checked with those steps");
});

test("a cache save a pull request can reach is refused unless it is gated to a trusted event or keyed by the pull request", () => {
  const save = (condition, key = "k-${{ github.sha }}") => workflow(PR, `    runs-on: x
    steps:
      - ${condition ? `if: ${condition}\n        ` : ""}uses: actions/cache/save@abc
        with:
          path: p
          key: ${key}`);
  assert.equal(checkWorkflow("w.yml", save("")).length, 1);
  assert.equal(checkWorkflow("w.yml", save("${{ !cancelled() && github.event_name == 'push' }}")).length, 0);
  assert.equal(checkWorkflow("w.yml", save("${{ github.event_name != 'pull_request' }}")).length, 0);
  assert.equal(checkWorkflow("w.yml", save("${{ github.event_name == 'push' || github.head_ref == 'mine' }}")).length, 1, "an escape for one branch still lets a pull request save");
  assert.equal(checkWorkflow("w.yml", save("", "k-pr-${{ github.event.pull_request.number }}")).length, 0);
  assert.equal(checkWorkflow("w.yml", workflow("  push:\n    branches: [main]", `    runs-on: x
    steps:
      - uses: actions/cache/save@abc
        with:
          key: k`)).length, 0, "a workflow no pull request starts can save");
});

test("a job gated to a trusted event may save, and a key from the job's env counts when that env names the pull request", () => {
  assert.equal(checkWorkflow("w.yml", workflow(PR, `    if: \${{ github.event_name == 'push' }}
    runs-on: x
    steps:
      - uses: actions/cache/save@abc
        with:
          key: k`)).length, 0);
  assert.equal(checkWorkflow("w.yml", workflow(PR, `    runs-on: x
    env:
      BRANCH: \${{ github.event.pull_request.number && format('pr-{0}', github.event.pull_request.number) || github.ref_name }}
    steps:
      - uses: actions/cache/save@abc
        with:
          key: overlay-\${{ env.BRANCH }}`)).length, 0);
});

test("a pull request job mounts a sticky disk only without committing it, and gets no cache credential", () => {
  const disk = (commit) => workflow(PR, `    runs-on: x
    steps:
      - uses: useblacksmith/stickydisk@abc
        with:
          key: tree
          path: /t${commit === undefined ? "" : `\n          commit: ${commit}`}`);
  assert.equal(checkWorkflow("w.yml", disk(undefined)).length, 1, "a sticky disk commits by default");
  assert.equal(checkWorkflow("w.yml", disk('"true"')).length, 1);
  assert.equal(checkWorkflow("w.yml", disk('"false"')).length, 0);
  assert.equal(checkWorkflow("w.yml", workflow(PR, `    runs-on: x
    steps:
      - run: sccache --start-server
        env:
          SCCACHE_BUCKET_KEY: \${{ secrets.SCCACHE_BUCKET_KEY }}`)).length, 1);
  assert.equal(checkWorkflow("w.yml", workflow(PR, `    runs-on: x
    env:
      ACTIONS_CACHE_TOKEN: \${{ secrets.ARDIA_CACHE_TOKEN }}
    steps:
      - run: true`)).length, 1);
});

test("pull_request_target and workflow_run workflows use no cache and never check out the pull request's code", () => {
  const privileged = (step) => workflow("  pull_request_target:", `    runs-on: x
    steps:
${step}`);
  assert.equal(checkWorkflow("w.yml", privileged(`      - uses: actions/cache@abc
        with:
          key: k`)).length, 1, "even actions/cache's own save would land in the base branch's scope");
  assert.equal(checkWorkflow("w.yml", privileged(`      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.pull_request.head.sha }}`)).length, 1);
  assert.equal(checkWorkflow("w.yml", privileged(`      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.repository.default_branch }}`)).length, 0);
  assert.equal(checkWorkflow("w.yml", workflow("  workflow_run:\n    workflows: [CI]", `    runs-on: x
    steps:
      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.workflow_run.head_sha }}`)).length, 1);
});

test("Release runs only from workflow_dispatch or workflow_call", () => {
  assert.equal(checkWorkflow(".github/workflows/release.yml", workflow("  workflow_dispatch:", "    runs-on: x\n    steps:\n      - run: true")).length, 0);
  assert.equal(checkWorkflow(".github/workflows/release.yml", workflow("  workflow_dispatch:\n  pull_request:", "    runs-on: x\n    steps:\n      - run: true")).length, 1);
});

test("a composite action never saves with actions/cache/save or commits a sticky disk, since any caller may be a pull request", () => {
  const action = (step) => `name: A
runs:
  using: composite
  steps:
${step}
`;
  assert.equal(checkAction("a.yml", action(`    - uses: actions/cache/save@abc
      with:
        key: k`)).length, 1);
  assert.equal(checkAction("a.yml", action(`    - uses: actions/cache@abc
      with:
        key: k`)).length, 0, "actions/cache's own save is scoped to the caller's ref");
  assert.equal(checkAction("a.yml", action(`    - uses: useblacksmith/stickydisk@abc
      with:
        key: k
        path: /t`)).length, 1);
});

test("quoted keys and values read the same as plain ones", () => {
  const quoted = `"name": T
"on":
  "pull_request":
jobs:
  "build":
    "runs-on": x
    "steps":
      - "uses": "actions/cache/save@abc"
        "with":
          "key": "k"
`;
  assert.equal(checkWorkflow("w.yml", quoted).length, 1);
  assert.equal(checkWorkflow("w.yml", `name: T
on:
  - pull_request
  - push
jobs:
  build:
    runs-on: x
    steps:
      - uses: 'actions/cache/save@abc'
        with:
          key: k
`).length, 1, "a trigger list in block form counts");
  assert.equal(checkWorkflow("w.yml", `name: T
on: [push, pull_request]
jobs:
  build:
    runs-on: x
    steps:
      - uses: actions/cache/save@abc
        with:
          key: k
`).length, 1, "an inline trigger list counts");
});

test("a condition counts as trusted only as a chain of && with a trusted event and no || or negated group", () => {
  assert.ok(trusted("${{ !cancelled() && github.event_name == 'push' && steps.x.outputs.cache-hit != 'true' }}"));
  assert.ok(trusted("github.event_name == 'schedule'"));
  assert.ok(!trusted("${{ github.event_name == 'push' || github.event_name == 'pull_request' }}"));
  assert.ok(!trusted("${{ github.event_name == 'push' || always() }}"));
  assert.ok(!trusted("${{ !(github.event_name == 'pull_request') }}"));
  assert.ok(!trusted("${{ github.event_name != 'pull_request' }}"), "!= 'pull_request' lets pull_request_target and unknown callers through");
  assert.ok(trusted("${{ github.event_name != 'pull_request' }}", { allowNotPullRequest: true }));
  assert.ok(!trusted("${{ contains(github.event_name, 'push') }}"));
  const target = (condition) => workflow("  pull_request_target:\n  pull_request:", `    runs-on: x
    steps:
      - if: ${condition}
        uses: actions/cache/save@abc
        with:
          key: k`);
  assert.ok(checkWorkflow("w.yml", target("${{ github.event_name != 'pull_request' }}")).some((p) => /can reach this cache save/.test(p)), "in a pull_request_target workflow != 'pull_request' isn't a gate");
});

test("a cache credential in the workflow's env reaches every pull request job", () => {
  const text = `name: T
on:
  pull_request:
env:
  SCCACHE_TOKEN: \${{ secrets.SCCACHE_TOKEN }}
jobs:
  build:
    runs-on: x
    steps:
      - run: true
`;
  assert.equal(checkWorkflow("w.yml", text).length, 1);
});

test("a reusable workflow a pull request workflow calls is checked as a pull request workflow", () => {
  const called = `name: Called
on:
  workflow_call:
jobs:
  build:
    runs-on: x
    steps:
      - uses: actions/cache/save@abc
        with:
          key: k
`;
  assert.equal(checkWorkflow("called.yml", called).length, 0, "alone, nothing a pull request starts reaches it");
  assert.equal(checkWorkflow("called.yml", called, { calledFromPullRequest: true }).length, 1);
});

test("a cache step written as a flow mapping or with inline inputs fails closed", () => {
  assert.ok(checkWorkflow("w.yml", workflow(PR, `    runs-on: x
    steps:
      - { uses: actions/cache/save@abc, with: { key: k } }`)).some((p) => /flow mapping/.test(p)));
  assert.ok(checkWorkflow("w.yml", workflow(PR, `    runs-on: x
    steps:
      - uses: actions/cache/save@abc
        with: { key: k }`)).some((p) => /with: inline/.test(p)));
});
