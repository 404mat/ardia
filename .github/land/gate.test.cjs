const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const gate = require("./gate.cjs");

const WORKFLOWS = path.resolve(__dirname, "..", "workflows");
let nextId = 1000;

function run(workflow, name, { app = "github-actions", status = "COMPLETED", conclusion = "SUCCESS", id = (nextId += 1), title = "" } = {}) {
  return { kind: "check", id, app, workflow, name, status, conclusion, title };
}

const conventions = () => run("Conventions", "conventions across the repository");
const greptile = (options = {}) => run("", gate.GREPTILE_CHECK, { app: gate.GREPTILE_APP, ...options });
const green = () => [conventions(), greptile(), run("Checks", "repository, vouch and stale tests")];

test("a head whose checks passed, that Greptile reviewed and nothing holds is ready", () => {
  assert.deepEqual(gate.evaluate({ contexts: green() }), { state: "success", reasons: [] });
});

test("a head Greptile hasn't reviewed waits, which is what let a PR merge unreviewed", () => {
  const verdict = gate.evaluate({ contexts: [conventions(), run("Checks", "repository, vouch and stale tests")] });
  assert.equal(verdict.state, "pending");
  assert.match(verdict.reasons.join("\n"), /Greptile hasn't reviewed/);
});

test("a Greptile review check from another app doesn't count", () => {
  const verdict = gate.evaluate({ contexts: [conventions(), run("", gate.GREPTILE_CHECK, { app: "someone-else" })] });
  assert.equal(verdict.state, "pending");
});

test("a skipped Greptile review blocks until it reviews or the PR is waived", () => {
  const skipped = [conventions(), greptile({ conclusion: "SKIPPED" })];
  assert.equal(gate.evaluate({ contexts: skipped }).state, "failure");
  assert.equal(gate.evaluate({ contexts: skipped, labels: [gate.GREPTILE_WAIVED] }).state, "success");
  assert.equal(gate.evaluate({ contexts: [conventions()], labels: [gate.GREPTILE_WAIVED] }).state, "success");
});

test("a running Greptile review waits", () => {
  assert.equal(gate.evaluate({ contexts: [conventions(), greptile({ status: "IN_PROGRESS", conclusion: "" })] }).state, "pending");
});

test("a hold label fails the gate, so auto-merge waits without a local list", () => {
  const verdict = gate.evaluate({ contexts: green(), labels: [gate.HOLD] });
  assert.equal(verdict.state, "failure");
  assert.match(verdict.reasons[0], /hold/);
});

test("an unvouched author waits for run-ci, a denounced one never lands", () => {
  assert.equal(gate.evaluate({ contexts: green(), labels: ["vouch:unvouched"] }).state, "failure");
  assert.equal(gate.evaluate({ contexts: green(), labels: ["vouch:unvouched", "run-ci"] }).state, "success");
  assert.equal(gate.evaluate({ contexts: green(), labels: ["vouch:denounced", "run-ci"] }).state, "failure");
});

test("a draft waits", () => {
  assert.equal(gate.evaluate({ contexts: green(), isDraft: true }).state, "pending");
});

test("a head whose workflows haven't started waits instead of passing on an empty list", () => {
  const verdict = gate.evaluate({ contexts: [greptile()] });
  assert.equal(verdict.state, "pending");
  assert.match(verdict.reasons.join("\n"), /Conventions hasn't started/);
});

test("a failed or cancelled check fails the gate, a skipped one doesn't", () => {
  for (const conclusion of ["FAILURE", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"]) {
    const verdict = gate.evaluate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion })] });
    assert.equal(verdict.state, "failure", conclusion);
    assert.match(verdict.reasons.join("\n"), /GPUI \/ GPUI crates/);
  }
  assert.equal(gate.evaluate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion: "SKIPPED" })] }).state, "success");
  assert.equal(gate.evaluate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion: "NEUTRAL" })] }).state, "success");
});

test("a running check waits, and a failure outranks it", () => {
  const running = run("Mac", "build", { status: "IN_PROGRESS", conclusion: "" });
  assert.equal(gate.evaluate({ contexts: [...green(), running] }).state, "pending");
  const verdict = gate.evaluate({ contexts: [...green(), running, run("Linux", "tour", { conclusion: "FAILURE" })] });
  assert.equal(verdict.state, "failure");
  assert.ok(verdict.reasons.some((reason) => /Running: Mac \/ build/.test(reason)));
});

test("only the latest run of a check counts, so a re-run that passed clears an old failure", () => {
  const failed = run("GPUI", "GPUI crates", { conclusion: "FAILURE", id: 10 });
  const passed = run("GPUI", "GPUI crates", { conclusion: "SUCCESS", id: 11 });
  assert.equal(gate.evaluate({ contexts: [...green(), passed, failed] }).state, "success");
  assert.equal(gate.evaluate({ contexts: [...green(), { ...failed, id: 12 }, passed] }).state, "failure");
});

test("checks with the same name in different workflows are kept apart", () => {
  const verdict = gate.evaluate({ contexts: [...green(), run("GPUI", "gate", { conclusion: "SUCCESS", id: 50 }), run("iOS", "gate", { conclusion: "FAILURE", id: 40 })] });
  assert.equal(verdict.state, "failure");
});

test("commit statuses count: failed fails, pending waits", () => {
  assert.equal(gate.evaluate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "ERROR" }] }).state, "failure");
  assert.equal(gate.evaluate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "PENDING" }] }).state, "pending");
  assert.equal(gate.evaluate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "SUCCESS" }] }).state, "success");
});

test("the gate's own check and the Land workflow's job never block the gate", () => {
  const own = [run("", gate.GATE, { status: "IN_PROGRESS", conclusion: "" }), run("Land", "evaluate", { status: "IN_PROGRESS", conclusion: "" })];
  assert.equal(gate.evaluate({ contexts: [...green(), ...own] }).state, "success");
  assert.equal(gate.evaluate({ contexts: [...green(), run("", gate.GATE, { app: "impostor", conclusion: "FAILURE" })] }).state, "failure");
});

test("a check list that couldn't be read whole never reads as green", () => {
  assert.equal(gate.evaluate({ contexts: green(), complete: false }).state, "pending");
});

test("titles fit and say what blocks", () => {
  assert.equal(gate.gateTitle({ state: "success", reasons: [] }), "Ready to land");
  const long = gate.gateTitle({ state: "pending", reasons: ["x".repeat(400), "y"] });
  assert.ok(long.length <= 120);
  assert.match(long, /^Waiting: x+… \(\+1 more\)$/);
  assert.equal(gate.gateTitle({ state: "failure", reasons: ["On hold"] }), "Blocked: On hold");
});

test("the gate writes only when its verdict changes, and never reopens a finished run", () => {
  const ok = { state: "success", reasons: [] };
  const waiting = { state: "pending", reasons: ["Running: Mac / build"] };
  assert.deepEqual(gate.gatePlan(ok, null), { action: "create", status: "completed", conclusion: "success", title: "Ready to land" });
  const same = { id: 7, status: "COMPLETED", conclusion: "SUCCESS", title: "Ready to land" };
  assert.equal(gate.gatePlan(ok, same).action, "none");
  assert.equal(gate.gatePlan(waiting, same).action, "create");
  const pending = { id: 8, status: "IN_PROGRESS", conclusion: "", title: "Waiting: Running: Mac / build" };
  assert.equal(gate.gatePlan(waiting, pending).action, "none");
  assert.deepEqual(gate.gatePlan(ok, pending), { action: "update", id: 8, status: "completed", conclusion: "success", title: "Ready to land" });
});

test("the newest gate run is the one compared", () => {
  const contexts = [run("", gate.GATE, { id: 3, title: "old" }), run("", gate.GATE, { id: 9, title: "new" }), run("", gate.GATE, { id: 5, app: "impostor" })];
  assert.equal(gate.latestGateRun(contexts).title, "new");
});

test("GraphQL nodes normalize to contexts", () => {
  const check = gate.normalizeContext({
    __typename: "CheckRun",
    databaseId: 4,
    name: "GPUI crates",
    status: "COMPLETED",
    conclusion: "SUCCESS",
    title: null,
    checkSuite: { app: { slug: "github-actions" }, workflowRun: { workflow: { name: "GPUI" } } },
  });
  assert.deepEqual(check, { kind: "check", id: 4, app: "github-actions", workflow: "GPUI", name: "GPUI crates", status: "COMPLETED", conclusion: "SUCCESS", title: "" });
  assert.deepEqual(gate.normalizeContext({ __typename: "StatusContext", context: "bug-fix-only", state: "SUCCESS" }), { kind: "status", name: "bug-fix-only", state: "SUCCESS" });
  assert.equal(gate.normalizeContext({ __typename: "Other" }), null);
  assert.equal(gate.normalizeContext(null), null);
});

test("events map to the pull requests they touch", () => {
  assert.deepEqual(gate.eventTargets("pull_request_target", { pull_request: { number: 5 } }), { numbers: [5] });
  assert.deepEqual(gate.eventTargets("workflow_run", { workflow_run: { head_sha: "abc", pull_requests: [] } }), { sha: "abc", listed: [] });
  assert.deepEqual(gate.eventTargets("check_run", { check_run: { head_sha: "def", pull_requests: [{ number: 2 }] } }), { sha: "def", listed: [{ number: 2 }] });
  assert.deepEqual(gate.eventTargets("schedule", {}), { sweep: true });
  assert.deepEqual(gate.eventTargets("workflow_dispatch", {}), { sweep: true });
});

function graphNode({ number = 1, state = "OPEN", isDraft = false, head = "h1", labels = [], contexts = [], hasNextPage = false, oid, updatedAt = new Date().toISOString() } = {}) {
  return {
    number,
    updatedAt,
    state,
    isDraft,
    headRefOid: head,
    labels: { nodes: labels.map((name) => ({ name })) },
    commits: { nodes: [{ commit: { oid: oid || head, statusCheckRollup: { contexts: { pageInfo: { hasNextPage, endCursor: "c" }, nodes: contexts } } } }] },
  };
}

const greptileNode = { __typename: "CheckRun", databaseId: 2, name: gate.GREPTILE_CHECK, status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { app: { slug: gate.GREPTILE_APP }, workflowRun: null } };
const conventionsNode = { __typename: "CheckRun", databaseId: 3, name: "conventions", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { app: { slug: "github-actions" }, workflowRun: { workflow: { name: "Conventions" } } } };
const gateNode = (status, conclusion, title, id = 9) => ({ __typename: "CheckRun", databaseId: id, name: gate.GATE, status, conclusion, title, checkSuite: { app: { slug: "github-actions" }, workflowRun: null } });

function fakeGithub(responses) {
  const calls = [];
  return {
    calls,
    graphql: async (query, variables) => {
      calls.push({ kind: "graphql", variables });
      const next = responses.shift();
      if (!next) throw new Error("unexpected query");
      return typeof next === "function" ? next(query, variables) : next;
    },
    rest: {
      checks: {
        create: async (params) => calls.push({ kind: "create", params }),
        update: async (params) => calls.push({ kind: "update", params }),
      },
      issues: {
        getLabel: async () => ({}),
        createLabel: async (params) => calls.push({ kind: "label", params }),
      },
    },
  };
}

const REPO = { owner: "o", repo: "r" };

test("a pull request event writes the gate on its head", async () => {
  const github = fakeGithub([{ repository: { pullRequest: graphNode({ number: 5, head: "abc", contexts: [greptileNode, conventionsNode] }) } }]);
  await gate.run({ github, context: { repo: REPO, eventName: "pull_request_target", payload: { pull_request: { number: 5 } } }, core: null });
  const create = github.calls.find((call) => call.kind === "create");
  assert.equal(create.params.head_sha, "abc");
  assert.equal(create.params.name, "Land gate");
  assert.equal(create.params.conclusion, "success");
});

test("a pending verdict updates the open gate run instead of adding one", async () => {
  const github = fakeGithub([{ repository: { pullRequest: graphNode({ contexts: [conventionsNode, gateNode("IN_PROGRESS", null, "Waiting: x", 77)] }) } }]);
  await gate.gatePull(github, REPO, await gate.readPull(github, REPO, 1), null);
  const update = github.calls.find((call) => call.kind === "update");
  assert.equal(update.params.check_run_id, 77);
  assert.equal(update.params.status, "in_progress");
  assert.equal(update.params.conclusion, undefined);
});

test("an unchanged verdict writes nothing, which keeps the token's budget", async () => {
  const github = fakeGithub([{ repository: { pullRequest: graphNode({ contexts: [conventionsNode, greptileNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] }) } }]);
  await gate.gatePull(github, REPO, await gate.readPull(github, REPO, 1), null);
  assert.equal(github.calls.filter((call) => call.kind !== "graphql").length, 0);
});

test("a closed pull request is left alone", async () => {
  const github = fakeGithub([{ repository: { pullRequest: graphNode({ state: "MERGED", contexts: [conventionsNode] }) } }]);
  await gate.gatePull(github, REPO, await gate.readPull(github, REPO, 1), null);
  assert.equal(github.calls.filter((call) => call.kind !== "graphql").length, 0);
});

test("checks past the first page are read before judging", async () => {
  const failed = { ...conventionsNode, databaseId: 30, name: "late", workflowRun: null, conclusion: "FAILURE", checkSuite: { app: { slug: "github-actions" }, workflowRun: { workflow: { name: "Mac" } } } };
  const github = fakeGithub([
    { repository: { pullRequest: graphNode({ contexts: [conventionsNode, greptileNode], hasNextPage: true }) } },
    (query, variables) => {
      assert.equal(variables.after, "c");
      return { repository: { pullRequest: graphNode({ contexts: [failed] }) } };
    },
  ]);
  const pull = await gate.readPull(github, REPO, 1);
  assert.equal(gate.evaluate(pull).state, "failure");
});

test("a head that moved between pages is never read as complete", async () => {
  const github = fakeGithub([{ repository: { pullRequest: graphNode({ head: "new", oid: "old", contexts: [conventionsNode, greptileNode] }) } }]);
  const pull = await gate.readPull(github, REPO, 1);
  assert.equal(pull.complete, false);
  assert.equal(gate.evaluate(pull).state, "pending");
});

test("a fork's run, which lists no pull requests, is found by its head", async () => {
  const github = fakeGithub([{ repository: { pullRequests: { pageInfo: { hasNextPage: false }, nodes: [{ number: 3, headRefOid: "x" }, { number: 4, headRefOid: "sha" }] } } }]);
  assert.deepEqual(await gate.pullsForHead(github, REPO, "sha", []), [4]);
  assert.deepEqual(await gate.pullsForHead(fakeGithub([]), REPO, "sha", [{ number: 9, head: { sha: "sha" } }, { number: 8, head: { sha: "other" } }]), [9]);
});

test("the sweep gates every open pull request and re-reads one with too many checks", async () => {
  const github = fakeGithub([
    { repository: { pullRequests: { pageInfo: { hasNextPage: false }, nodes: [graphNode({ number: 1, contexts: [conventionsNode, greptileNode] }), graphNode({ number: 2, hasNextPage: true })] } } },
    { repository: { pullRequest: graphNode({ number: 2, head: "h2", contexts: [conventionsNode] }) } },
  ]);
  await gate.sweep(github, REPO, null);
  const writes = github.calls.filter((call) => call.kind === "create").map((call) => [call.params.head_sha, call.params.status]);
  assert.deepEqual(writes, [["h1", "completed"], ["h2", "in_progress"]]);
});

function workflowName(text) {
  return /^name: (.+)$/m.exec(text)[1].trim();
}

test("the gate re-runs when any pull request workflow finishes", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  const listed = [.../workflow_run:\n[\s\S]*?workflows:\n((?:\s+- .+\n)+)/.exec(land)[1].matchAll(/- (.+)/g)].map(([, name]) => name.trim()).sort();
  const expected = fs
    .readdirSync(WORKFLOWS)
    .filter((name) => name.endsWith(".yml") && name !== "land.yml")
    .map((name) => fs.readFileSync(path.join(WORKFLOWS, name), "utf8"))
    .filter((text) => /^ {2}(pull_request|pull_request_target):/m.test(text))
    .map(workflowName)
    .sort();
  assert.deepEqual(listed, expected);
  assert.ok(expected.includes(gate.ANCHOR_WORKFLOW));
});

test("the anchor workflow runs on every pull request, with no path filter", () => {
  const text = fs.readFileSync(path.join(WORKFLOWS, "conventions.yml"), "utf8");
  assert.equal(workflowName(text), gate.ANCHOR_WORKFLOW);
  assert.match(text, /^ {2}pull_request:\s*$/m);
  const block = /^ {2}pull_request:\n((?: {4}.+\n)*)/m.exec(text);
  assert.ok(!block || !/paths/.test(block[1]), "Conventions must run on every pull request");
});

test("the Land workflow never checks out or runs pull request code", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  assert.match(land, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.match(land, /persist-credentials: false/);
  assert.doesNotMatch(land, /head\.ref|head_branch|github\.head_ref|pull_request\.head\.sha \}\}\n\s+persist/);
  assert.doesNotMatch(land, /contents: write|actions: write|pull-requests: write/);
  assert.equal(workflowName(land), gate.GATE_WORKFLOW);
});

test("the labels the gate reads are the ones that re-run it", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  for (const name of [gate.HOLD, gate.GREPTILE_WAIVED, "run-ci", "vouch:unvouched", "vouch:denounced"]) assert.ok(land.includes(`"${name}"`), name);
});

test("one pull request the sweep can't write doesn't stop the rest, and the run still fails", async () => {
  const github = fakeGithub([
    { repository: { pullRequests: { pageInfo: { hasNextPage: false }, nodes: [graphNode({ number: 1, head: "h1", contexts: [conventionsNode] }), graphNode({ number: 2, head: "h2", contexts: [conventionsNode] })] } } },
  ]);
  const create = github.rest.checks.create;
  github.rest.checks.create = async (params) => {
    if (params.head_sha === "h1") throw new Error("boom");
    return create(params);
  };
  await assert.rejects(gate.sweep(github, REPO, null), /#1: boom/);
  assert.deepEqual(github.calls.filter((call) => call.kind === "create").map((call) => call.params.head_sha), ["h2"]);
});

test("the sweep heals recent pull requests and stops at the first one quiet for days", async () => {
  const now = Date.parse("2026-11-30T12:00:00Z");
  const old = new Date(now - (gate.SWEEP_DAYS + 1) * 24 * 60 * 60 * 1000).toISOString();
  const github = fakeGithub([
    { repository: { pullRequests: { pageInfo: { hasNextPage: true, endCursor: "p2" }, nodes: [graphNode({ number: 1, head: "h1", updatedAt: new Date(now).toISOString() }), graphNode({ number: 2, head: "h2", updatedAt: old }), graphNode({ number: 3, head: "h3" })] } } },
  ]);
  await gate.sweep(github, REPO, null, now);
  assert.deepEqual(github.calls.filter((call) => call.kind === "create").map((call) => call.params.head_sha), ["h1"]);
  assert.equal(github.calls.filter((call) => call.kind === "graphql").length, 1);
});
