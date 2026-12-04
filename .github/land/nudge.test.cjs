const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const YAML = require("yaml");
const nudge = require("./nudge.cjs");

const NOW = Date.parse("2026-12-04T12:00:00Z");
const secondsAgo = (minutes) => String(Math.floor((NOW - minutes * 60000) / 1000));
const WORKFLOWS = path.resolve(__dirname, "..", "workflows");
const context = { repo: { owner: "o", repo: "r" }, payload: { repository: { default_branch: "main" } } };

function fakeGithub({ runs = [] } = {}) {
  const calls = [];
  const github = {
    calls,
    rest: {
      actions: {
        listWorkflowRuns: async (params) => {
          calls.push({ kind: "list", params });
          return { data: { total_count: runs.length, workflow_runs: runs } };
        },
        createWorkflowDispatch: async (params) => {
          calls.push({ kind: "dispatch", params });
          return { status: 204 };
        },
      },
    },
  };
  return github;
}

function fakeCore() {
  const lines = [];
  return { lines, info: (line) => lines.push(line), warning: (line) => lines.push(line) };
}

test("a board under 5 minutes old costs no API call", async () => {
  for (const minutes of [0, 1, 4.9]) {
    const github = fakeGithub();
    const core = fakeCore();
    const result = await nudge.run({ github, context, core, boardWrittenAt: secondsAgo(minutes), now: NOW });
    assert.equal(result.action, "fresh", String(minutes));
    assert.deepEqual(github.calls, [], String(minutes));
    assert.match(core.lines.join("\n"), /fresh|old/);
  }
});

test("a stale board with a shepherd run from the last 5 minutes makes only the list call", async () => {
  const github = fakeGithub({ runs: [{ id: 42, status: "queued", created_at: new Date(NOW - 60000).toISOString() }] });
  const core = fakeCore();
  const result = await nudge.run({ github, context, core, boardWrittenAt: secondsAgo(30), now: NOW });
  assert.equal(result.action, "running");
  assert.deepEqual(github.calls, [{ kind: "list", params: { owner: "o", repo: "r", workflow_id: "pr-shepherd.yml", created: `>=${new Date(NOW - 5 * 60000).toISOString()}`, per_page: 1 } }]);
  assert.match(core.lines.join("\n"), /42/);
});

test("a stale board with no recent shepherd run dispatches the shepherd and the sweep on the default branch", async () => {
  const github = fakeGithub();
  const core = fakeCore();
  const result = await nudge.run({ github, context, core, boardWrittenAt: secondsAgo(1167), now: NOW });
  assert.equal(result.action, "dispatched");
  assert.equal(github.calls.length, 3);
  assert.equal(github.calls[0].kind, "list");
  const dispatches = github.calls.slice(1).map((call) => call.params).sort((a, b) => a.workflow_id.localeCompare(b.workflow_id));
  assert.deepEqual(dispatches, [
    { owner: "o", repo: "r", workflow_id: "land.yml", ref: "main", inputs: { sha: "" } },
    { owner: "o", repo: "r", workflow_id: "pr-shepherd.yml", ref: "main" },
  ]);
  assert.match(core.lines.join("\n"), /1167 min/);
});

test("a missing or unreadable board counts as stale", async () => {
  for (const boardWrittenAt of [null, undefined, "", "not a time", "-5"]) {
    const github = fakeGithub();
    const result = await nudge.run({ github, context, core: fakeCore(), boardWrittenAt, now: NOW });
    assert.equal(result.action, "dispatched", JSON.stringify(boardWrittenAt));
    assert.equal(github.calls.filter((call) => call.kind === "dispatch").length, 2, JSON.stringify(boardWrittenAt));
  }
});

test("a board dated far in the future counts as stale", async () => {
  const github = fakeGithub();
  const result = await nudge.run({ github, context, core: fakeCore(), boardWrittenAt: secondsAgo(-60), now: NOW });
  assert.equal(result.action, "dispatched");
});

test("a failed dispatch fails the run", async () => {
  const github = fakeGithub();
  github.rest.actions.createWorkflowDispatch = async () => {
    throw Object.assign(new Error("Server Error"), { status: 500 });
  };
  await assert.rejects(nudge.run({ github, context, core: fakeCore(), boardWrittenAt: null, now: NOW }), /Server Error/);
});

const land = () => YAML.parse(fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8"));

test("the nudge job holds only actions: write and collapses bursts", () => {
  const job = land().jobs.nudge;
  assert.ok(job, "land.yml has a nudge job");
  assert.deepEqual(job.permissions, { actions: "write" });
  assert.deepEqual(job.concurrency, { group: "land-nudge", "cancel-in-progress": true });
});

test("the nudge job never runs on the events it dispatches or on its own checks", () => {
  const condition = land().jobs.nudge.if;
  assert.match(condition, /github\.event_name != 'schedule'/);
  assert.match(condition, /github\.event_name != 'workflow_dispatch'/);
  assert.match(condition, /github\.event_name != 'check_run' \|\| github\.event\.check_run\.app\.slug != 'github-actions'/);
  assert.doesNotMatch(condition, /event_name == /);
});

test("the nudge job checks out only the default branch, reads no pull request data and fetches the board anonymously", () => {
  const job = land().jobs.nudge;
  const checkouts = job.steps.filter((step) => String(step.uses).startsWith("actions/checkout@"));
  assert.equal(checkouts.length, 1);
  assert.equal(checkouts[0].with.ref, "${{ github.event.repository.default_branch }}");
  assert.equal(checkouts[0].with["persist-credentials"], false);
  assert.equal(checkouts[0].with["sparse-checkout"], ".github/land");
  const text = JSON.stringify(job);
  assert.doesNotMatch(text, /github\.event\.pull_request|head_sha|head_ref|head\.sha|head\.ref/);
  const board = job.steps.find((step) => step.id === "board");
  assert.ok(board, "a step reads the board's age");
  assert.doesNotMatch(board.run, /\$\{\{/);
  assert.doesNotMatch(board.run, /TOKEN|Authorization|extraheader/i);
  assert.match(board.run, /fetch .*--depth=1 .*"\$GITHUB_SERVER_URL\/\$GITHUB_REPOSITORY" refs\/heads\/pr-board/);
  assert.match(board.run, /%ct/);
  const script = job.steps.find((step) => String(step.uses).startsWith("actions/github-script@"));
  assert.deepEqual(script.env, { BOARD_WRITTEN_AT: "${{ steps.board.outputs.written_at }}" });
  assert.match(script.with.script, /\.github\/land\/nudge\.cjs/);
});

test("the nudge job uses the same action pins as the other Land jobs", () => {
  const { jobs } = land();
  const pins = (job) => job.steps.filter((step) => step.uses).map((step) => step.uses).sort();
  assert.deepEqual(pins(jobs.nudge), pins(jobs.sweep));
});
