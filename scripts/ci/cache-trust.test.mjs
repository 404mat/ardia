import assert from "node:assert/strict";
import { test } from "node:test";
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { checkRepo, checkTexts, evaluate, reaching } from "./cache-trust.mjs";

const ROOT = fileURLToPath(new URL("../../", import.meta.url));

const workflow = (on, steps, { jobIf = "", env = "", jobEnv = "" } = {}) => `name: T
on:
${on}
${env ? `env:\n${env}\n` : ""}jobs:
  build:
${jobIf ? `    if: ${jobIf}\n` : ""}    runs-on: x
${jobEnv ? `    env:\n${jobEnv}\n` : ""}    steps:
${steps}
`;
const PR = "  pull_request:\n  push:\n    branches: [main]";
const save = (condition = "", key = "k-${{ github.sha }}") => `      - ${condition ? `if: ${condition}\n        ` : ""}uses: actions/cache/save@abc
        with:
          path: p
          key: ${key}`;
const problems = (text, extra = {}) => checkTexts({ workflows: { "w.yml": text, ...extra } });

test("no untrusted run in this repository can write a cache a trusted run restores", () => {
  assert.deepEqual(checkRepo(ROOT), []);
});

test("the check sees this repository's untrusted events, reusable calls and composite actions", () => {
  const breach = (workflows, actions = {}) => checkTexts({ workflows, actions });
  const real = (path) => readFileSync(new URL(`../../${path}`, import.meta.url), "utf8");
  assert.ok(breach({ "w.yml": real(".github/workflows/rust.yml").replace("github.event_name == 'push' && steps.cache.outputs.cache-hit != 'true'", "steps.cache.outputs.cache-hit != 'true'") }).some((p) => /rust\.yml|w\.yml/.test(p) && /cache save/.test(p)), "rust.yml's core-rs save is what keeps pull requests out");
  const action = real(".github/actions/core-rs-xcframework/action.yml").replace("github.event_name == 'push' && ", "");
  assert.ok(breach({ "w.yml": workflow(PR, "      - uses: ./.github/actions/core-rs-xcframework") }, { "core-rs-xcframework": action }).some((p) => /core-rs-xcframework/.test(p)), "a composite action is checked against the events of the step that uses it");
  assert.deepEqual(breach({ "w.yml": workflow("  push:", "      - uses: ./.github/actions/core-rs-xcframework") }, { "core-rs-xcframework": action }), [], "a push caller lets the composite action save");
});

test("an event comparison counts only where it decides the condition", () => {
  assert.equal(evaluate("${{ !cancelled() && github.event_name == 'push' && steps.x.outputs.cache-hit != 'true' }}", "pull_request"), false);
  assert.equal(evaluate("github.event_name == 'schedule'", "pull_request_target"), false);
  assert.equal(evaluate("${{ github.event_name == 'push' || github.event_name == 'workflow_dispatch' }}", "pull_request"), false, "an || of trusted events still keeps pull requests out");
  assert.equal(evaluate("${{ github.event_name == 'push' || always() }}", "pull_request"), null);
  assert.equal(evaluate("${{ !(github.event_name == 'pull_request') }}", "pull_request"), false);
  assert.equal(evaluate("${{ !(github.event_name == 'pull_request') }}", "pull_request_target"), true);
  assert.equal(evaluate("${{ contains(format('{0}', github.event_name == 'push'), 'true') }}", "pull_request"), null, "a comparison inside a function's argument decides nothing");
  assert.equal(evaluate("${{ contains(fromJSON('[\"push\"]'), github.event_name) }}", "pull_request"), null);
  assert.equal(evaluate("${{ github.event_name == 'push' }} extra", "pull_request"), null, "text around an expression makes a string, which is always true");
  assert.equal(evaluate("github.event_name == 'PUSH'", "push"), true, "comparisons ignore case as Actions does");
  assert.equal(evaluate("github.event_name == ", "pull_request"), null, "an expression that doesn't parse decides nothing");
  assert.deepEqual([...reaching("${{ github.event_name != 'pull_request' }}", new Set(["pull_request", "pull_request_target"]))], ["pull_request_target"]);
});

test("a pull request run's cache save needs a trusted gate or a key naming the pull request", () => {
  assert.equal(problems(workflow(PR, save())).length, 1);
  assert.equal(problems(workflow(PR, save("${{ !cancelled() && github.event_name == 'push' }}"))).length, 0);
  assert.equal(problems(workflow(PR, save("${{ github.event_name == 'push' || github.head_ref == 'mine' }}"))).length, 1, "an escape for one branch still lets a pull request save");
  assert.equal(problems(workflow(PR, save("${{ format('{0}', github.event_name == 'push') }}"))).length, 1);
  assert.equal(problems(workflow(PR, save("", "k-pr-${{ github.event.pull_request.number }}"))).length, 0);
  assert.equal(problems(workflow("  push:\n    branches: [main]", save())).length, 0, "a workflow no untrusted event starts can save");
  assert.equal(problems(workflow(PR, save(), { jobIf: "${{ github.event_name == 'push' }}" })).length, 0, "a job gated to a trusted event can save");
});

test("a key's env reference resolves step over job over workflow", () => {
  const keyed = (stepEnv) => workflow(PR, `      - uses: actions/cache/save@abc
${stepEnv ? `        env:\n${stepEnv}\n` : ""}        with:
          key: overlay-\${{ env.BRANCH }}`, {
    env: "  BRANCH: pr-${{ github.event.pull_request.number }}",
    jobEnv: "      BRANCH: ${{ github.ref_name }}",
  });
  assert.equal(problems(keyed("")).length, 1, "the job's env hides the workflow's");
  assert.equal(problems(keyed("          BRANCH: pr-${{ github.event.pull_request.number }}")).length, 0, "the step's env wins");
});

test("pull request jobs mount a sticky disk without committing it and get no cache credential", () => {
  const disk = (commit) => workflow(PR, `      - uses: useblacksmith/stickydisk@abc
        with:
          key: tree
          path: /t${commit === undefined ? "" : `\n          commit: ${commit}`}`);
  assert.equal(problems(disk(undefined)).length, 1, "a sticky disk commits by default");
  assert.equal(problems(disk('"true"')).length, 1);
  assert.equal(problems(disk("${{ github.event_name == 'push' }}")).length, 1, "an expression for commit can't be read, so it fails");
  assert.equal(problems(disk('"false"')).length, 0);
  assert.equal(problems(disk("false")).length, 0);
  assert.equal(problems(workflow(PR, `      - run: sccache --start-server
        env:
          TOKEN: \${{ secrets.SCCACHE_BUCKET_KEY }}`)).length, 1);
  assert.equal(problems(workflow(PR, "      - run: true", { jobEnv: "      TOKEN: ${{ secrets.ARDIA_CACHE_TOKEN }}" })).length, 1);
  assert.equal(problems(workflow(PR, "      - run: true", { env: "  TOKEN: ${{ secrets.ARDIA_CACHE_TOKEN }}" })).length, 1);
});

test("events other than pull_request work in the base branch's scope, so they use no cache and check out no pull request code", () => {
  for (const on of ["  pull_request_target:", "  workflow_run:\n    workflows: [CI]", "  issue_comment:"]) {
    assert.equal(problems(workflow(on, `      - uses: actions/cache@abc
        with:
          key: k`)).length, 1, `${on.trim()} restores and saves nothing`);
  }
  assert.equal(problems(workflow("  pull_request_target:", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.pull_request.head.sha }}`)).length, 1);
  assert.equal(problems(workflow("  workflow_run:\n    workflows: [CI]", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.workflow_run.head_sha }}`)).length, 1);
  assert.equal(problems(workflow("  pull_request_target:", `      - uses: actions/checkout@abc
        with:
          ref: \${{ github.event.repository.default_branch }}`)).length, 0);
  assert.equal(problems(workflow("  pull_request_target:\n  pull_request:", save("${{ github.event_name != 'pull_request' }}"))).length, 2, "!= 'pull_request' lets pull_request_target in");
});

test("a reusable workflow is checked with every untrusted event that reaches the job calling it, however deep", () => {
  const called = `name: Called
on:
  workflow_call:
jobs:
  build:
    runs-on: x
    steps:
      - uses: actions/cache@abc
        with:
          key: k
`;
  const caller = (on, name) => `name: Caller
on:
${on}
jobs:
  call:
    uses: ./.github/workflows/${name}
`;
  assert.deepEqual(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  pull_request:", "called.yml") } }), [], "pull_request runs may use actions/cache");
  assert.equal(checkTexts({ workflows: { "called.yml": called, "middle.yml": caller("  workflow_call:", "called.yml"), "w.yml": caller("  pull_request_target:", "middle.yml") } }).length, 1, "pull_request_target two calls away still reaches the cache");
  assert.equal(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  workflow_run:\n    workflows: [CI]", "called.yml") } }).length, 1);
  assert.deepEqual(checkTexts({ workflows: { "called.yml": called, "w.yml": caller("  push:", "called.yml") } }), []);
});

test("quoted keys, comments and anchors read as Actions reads them", () => {
  const quoted = `"name": T
"on":
  "pull_request":
jobs:
  "build":
    "runs-on": x
    "steps":
      - "uses": "actions/cache/save@abc" # a comment
        "with":
          "key": "k"
`;
  assert.equal(problems(quoted).length, 1);
  assert.equal(problems(`name: T
on: [push, pull_request]
jobs:
  build:
    runs-on: x
    steps:
      - &saving
        uses: actions/cache/save@abc
        with: { key: k }
  again:
    runs-on: x
    steps:
      - *saving
`).length, 2, "an inline trigger list, an inline with: and an aliased step are read");
  assert.equal(problems(`name: T
on:
  pull_request:
jobs:
  build:
    runs-on: x
    steps:
      - <<: { uses: actions/cache/save@abc }
        with:
          key: k
`).length, 1, "a merge key is resolved");
  assert.ok(problems("name: T\non: [pull_request\n").some((p) => /doesn't parse/.test(p)), "YAML that doesn't parse fails the check");
});

test("Release runs only from workflow_dispatch or workflow_call", () => {
  const release = (on) => checkTexts({ workflows: { "release.yml": workflow(on, "      - run: true") } });
  assert.equal(release("  workflow_dispatch:").length, 0);
  assert.equal(release("  workflow_dispatch:\n  pull_request:").length, 1);
});
