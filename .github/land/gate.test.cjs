const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const YAML = require("yaml");
const gate = require("./gate.cjs");

const WORKFLOWS = path.resolve(__dirname, "..", "workflows");
let nextId = 1000;

function run(workflow, name, { app = "github-actions", status = "COMPLETED", conclusion = "SUCCESS", id = (nextId += 1), title = "", suiteId = id, event = workflow ? "pull_request" : "", runId = 0 } = {}) {
  return { kind: "check", id, suiteId, app, workflow, event, runId, name, status, conclusion, title };
}

const conventions = (options = {}) => run("Conventions", "conventions across the repository", options);
const greptile = (options = {}) => run("", gate.GREPTILE_CHECK, { app: gate.GREPTILE_APP, ...options });
const LINKED = { state: "linked", numbers: [12] };
const evalGate = ({ trusted = true, optedIn = true, issue = LINKED, ...options }) => gate.evaluate({ ...options, issue, labels: [...(options.labels || []), ...(trusted ? ["vouch:trusted"] : []), ...(optedIn ? ["land"] : [])], contexts: options.contexts || [] });
const green = () => [conventions(), greptile(), run("Checks", "repository, vouch and stale tests")];

test("a head whose checks passed, that Greptile reviewed and nothing holds is ready", () => {
  assert.deepEqual(evalGate({ contexts: green() }), { state: "success", reasons: [] });
});

test("a head Greptile hasn't reviewed waits, which is what let a PR merge unreviewed", () => {
  const verdict = evalGate({ contexts: [conventions(), run("Checks", "repository, vouch and stale tests")] });
  assert.equal(verdict.state, "pending");
  assert.match(verdict.reasons.join("\n"), /Greptile hasn't reviewed/);
});

test("a Greptile review check from another app doesn't count", () => {
  const verdict = evalGate({ contexts: [conventions(), run("", gate.GREPTILE_CHECK, { app: "someone-else" })] });
  assert.equal(verdict.state, "pending");
});

test("a Greptile review that didn't pass blocks until it reviews or the PR is waived", () => {
  for (const conclusion of ["SKIPPED", "NEUTRAL", ""]) {
    const contexts = [conventions(), greptile({ conclusion })];
    assert.equal(evalGate({ contexts }).state, "failure", conclusion);
    assert.equal(evalGate({ contexts, labels: [gate.GREPTILE_WAIVED] }).state, "success", conclusion);
  }
  const skipped = [conventions(), greptile({ conclusion: "SKIPPED" })];
  assert.equal(evalGate({ contexts: [conventions()], labels: [gate.GREPTILE_WAIVED] }).state, "success");
});

test("a running Greptile review waits", () => {
  assert.equal(evalGate({ contexts: [conventions(), greptile({ status: "IN_PROGRESS", conclusion: "" })] }).state, "pending");
});

test("a hold label fails the gate, so auto-merge waits without a local list", () => {
  const verdict = evalGate({ contexts: green(), labels: [gate.HOLD] });
  assert.equal(verdict.state, "failure");
  assert.match(verdict.reasons[0], /hold/);
});

test("an unvouched author's PR never lands on its own, even after run-ci, whose skipped builds would read as passed", () => {
  assert.equal(evalGate({ contexts: green(), labels: ["vouch:unvouched"] }).state, "failure");
  assert.equal(evalGate({ contexts: green(), labels: ["vouch:unvouched", "run-ci"] }).state, "failure");
  assert.equal(evalGate({ contexts: green(), labels: ["vouch:denounced", "run-ci"] }).state, "failure");
});

test("a workflow whose jobs haven't all appeared yet keeps the gate waiting", () => {
  const suites = [{ id: 1, status: "IN_PROGRESS", app: "github-actions", workflow: "Checks", event: "pull_request", hasRun: true }];
  const verdict = evalGate({ contexts: green(), suites });
  assert.equal(verdict.state, "pending");
  assert.match(verdict.reasons.join("\n"), /Checks \(starting\)/);
  const ignored = [
    { id: 2, status: "QUEUED", app: "greptile-apps", workflow: "", hasRun: false },
    { id: 3, status: "IN_PROGRESS", app: "github-actions", workflow: "Land", hasRun: true },
    { id: 4, status: "QUEUED", app: "github-actions", workflow: "", hasRun: false },
  ];
  assert.equal(evalGate({ contexts: green(), suites: ignored }).state, "success");
  assert.equal(evalGate({ contexts: green(), suitesComplete: false }).state, "pending");
});

test("Conventions counts only from a pull_request run", () => {
  assert.equal(evalGate({ contexts: [conventions({ event: "push" }), greptile()] }).state, "pending");
  assert.equal(evalGate({ contexts: [run("Other", "x"), greptile(), { ...conventions(), workflow: "Conventions lookalike" }] }).state, "pending");
});

test("labels that couldn't all be read never read as green", () => {
  assert.equal(evalGate({ contexts: green(), labelsComplete: false }).state, "pending");
});

test("a draft waits", () => {
  assert.equal(evalGate({ contexts: green(), isDraft: true }).state, "pending");
});

test("a head whose workflows haven't started waits instead of passing on an empty list", () => {
  const verdict = evalGate({ contexts: [greptile()] });
  assert.equal(verdict.state, "pending");
  assert.match(verdict.reasons.join("\n"), /Conventions hasn't started/);
});

test("a failed or cancelled check fails the gate, a skipped one doesn't", () => {
  for (const conclusion of ["FAILURE", "CANCELLED", "TIMED_OUT", "ACTION_REQUIRED", "STARTUP_FAILURE"]) {
    const verdict = evalGate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion })] });
    assert.equal(verdict.state, "failure", conclusion);
    assert.match(verdict.reasons.join("\n"), /GPUI \/ GPUI crates/);
  }
  assert.equal(evalGate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion: "SKIPPED" })] }).state, "success");
  assert.equal(evalGate({ contexts: [...green(), run("GPUI", "GPUI crates", { conclusion: "NEUTRAL" })] }).state, "success");
});

test("a focused GPUI PR can skip the bundle and desktop harness checks", () => {
  const contexts = [
    ...green(),
    run("GPUI", "GPUI crates", { conclusion: "SUCCESS" }),
    ...["GPUI macOS bundle", "GPUI attached (Linux x64)", "GPUI attached (Windows x64)"]
      .map((name) => run("GPUI", name, { conclusion: "SKIPPED" })),
  ];
  assert.equal(evalGate({ contexts }).state, "success");
});

test("a running check waits, and a failure outranks it", () => {
  const running = run("Mac", "build", { status: "IN_PROGRESS", conclusion: "" });
  assert.equal(evalGate({ contexts: [...green(), running] }).state, "pending");
  const verdict = evalGate({ contexts: [...green(), running, run("Linux", "tour", { conclusion: "FAILURE" })] });
  assert.equal(verdict.state, "failure");
  assert.ok(verdict.reasons.some((reason) => /Running: Mac \/ build/.test(reason)));
});

test("only the latest run of a check counts, so a re-run that passed clears an old failure", () => {
  const failed = run("GPUI", "GPUI crates", { conclusion: "FAILURE", id: 10 });
  const passed = run("GPUI", "GPUI crates", { conclusion: "SUCCESS", id: 11 });
  assert.equal(evalGate({ contexts: [...green(), passed, failed] }).state, "success");
  assert.equal(evalGate({ contexts: [...green(), { ...failed, id: 12, suiteId: 12 }, passed] }).state, "failure");
});

test("jobs sharing a name inside one run all count, so a matrix leg's failure isn't hidden", () => {
  const legs = [run("Browser", "browser tests, share ${{ matrix.shard }} of 6", { id: 60, suiteId: 9, conclusion: "FAILURE" }), run("Browser", "browser tests, share ${{ matrix.shard }} of 6", { id: 61, suiteId: 9 })];
  assert.equal(evalGate({ contexts: [...green(), ...legs] }).state, "failure");
  const rerun = run("Browser", "browser tests, share ${{ matrix.shard }} of 6", { id: 70, suiteId: 10 });
  assert.equal(evalGate({ contexts: [...green(), ...legs, rerun] }).state, "success");
});

test("checks with the same name in different workflows are kept apart", () => {
  const verdict = evalGate({ contexts: [...green(), run("GPUI", "gate", { conclusion: "SUCCESS", id: 50 }), run("iOS", "gate", { conclusion: "FAILURE", id: 40 })] });
  assert.equal(verdict.state, "failure");
});

test("commit statuses count: failed fails, pending waits", () => {
  assert.equal(evalGate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "ERROR" }] }).state, "failure");
  assert.equal(evalGate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "PENDING" }] }).state, "pending");
  assert.equal(evalGate({ contexts: [...green(), { kind: "status", name: "bug-fix-only", state: "SUCCESS" }] }).state, "success");
});

test("the gate ignores its own running job and keeps Land startup failures until a newer run", () => {
  const own = [run("", gate.GATE, { status: "IN_PROGRESS", conclusion: "" }), run("Land", "evaluate", { status: "IN_PROGRESS", conclusion: "" })];
  assert.equal(evalGate({ contexts: [...green(), ...own] }).state, "success");
  assert.equal(evalGate({ contexts: [...green(), run("", gate.GATE, { app: "impostor", conclusion: "FAILURE" })] }).state, "failure");
  const startup = { id: 2, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: "github-actions", workflow: "Land", event: "pull_request_target", hasRun: true };
  assert.equal(evalGate({ contexts: green(), suites: [startup] }).state, "failure");
  assert.equal(evalGate({ contexts: green(), suites: [startup, { ...startup, id: 3, status: "IN_PROGRESS", conclusion: "" }] }).state, "success");
});

test("a check list that couldn't be read whole never reads as green", () => {
  assert.equal(evalGate({ contexts: green(), complete: false }).state, "pending");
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
  assert.deepEqual(check, { kind: "check", id: 4, suiteId: 0, app: "github-actions", workflow: "GPUI", event: "", runId: 0, name: "GPUI crates", status: "COMPLETED", conclusion: "SUCCESS", title: "" });
  assert.deepEqual(gate.normalizeContext({ __typename: "StatusContext", context: "bug-fix-only", state: "SUCCESS" }), { kind: "status", name: "bug-fix-only", state: "SUCCESS" });
  assert.equal(gate.normalizeContext({ __typename: "Other" }), null);
  assert.equal(gate.normalizeContext(null), null);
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
  assert.match(land, /^permissions: \{\}$/m);
  const evaluateJob = /^ {2}evaluate:\n([\s\S]*?)\n {2}sweep:/m.exec(land)[1];
  const sweepJob = /^ {2}sweep:\n([\s\S]*)$/m.exec(land)[1];
  assert.doesNotMatch(evaluateJob, /contents: write|actions: write|pull-requests: write|issues: write/);
  assert.match(evaluateJob, /checks: write/);
  assert.match(sweepJob, /if: \$\{\{ github\.event_name == 'schedule' \|\| \(github\.event_name == 'workflow_dispatch' && inputs\.sha == ''\) \}\}/);
  assert.doesNotMatch(sweepJob, /checks: write|contents: write/);
  assert.equal(workflowName(land), gate.GATE_WORKFLOW);
});

test("the gate re-runs when a check starts or restarts, not only when it finishes", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  assert.match(land, /workflow_run:\n {4}types: \[requested, in_progress, completed\]/);
  assert.match(land, /check_run:\n {4}types: \[created, rerequested, completed\]/);
});

test("the labels the gate reads are the ones that re-run it", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  for (const name of [gate.HOLD, gate.GREPTILE_WAIVED, "vouch:trusted", "vouch:unvouched", "vouch:denounced"]) assert.ok(land.includes(`"${name}"`), name);
});


test("events map to the head and the pull requests they name", () => {
  assert.deepEqual(gate.eventTargets("pull_request_target", { pull_request: { number: 5, head: { sha: "s5" } } }), { sha: "s5", numbers: [5] });
  assert.deepEqual(gate.eventTargets("workflow_run", { workflow_run: { head_sha: "abc", pull_requests: [] } }), { sha: "abc", numbers: [] });
  assert.deepEqual(gate.eventTargets("check_run", { check_run: { head_sha: "def", pull_requests: [{ number: 2, head: { sha: "def" } }, { number: 3, head: { sha: "old" } }] } }), { sha: "def", numbers: [2] });
  assert.deepEqual(gate.eventTargets("schedule", {}), { sweep: true });
  assert.deepEqual(gate.eventTargets("workflow_dispatch", {}), { sweep: true });
});

const sha = (n) => String(n).repeat(40).slice(0, 40);
const conventionsNode = { __typename: "CheckRun", databaseId: 3, name: "conventions", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 30, app: { slug: "github-actions" }, workflowRun: { databaseId: 300, event: "pull_request", workflow: { name: "Conventions" } } } };
const greptileNode = { __typename: "CheckRun", databaseId: 2, name: gate.GREPTILE_CHECK, status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 20, app: { slug: gate.GREPTILE_APP }, workflowRun: null } };
const linkedNode = { __typename: "CheckRun", databaseId: 4, name: "linked-issue", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { databaseId: 31, app: { slug: "github-actions" }, workflowRun: { databaseId: 301, event: "pull_request_target", workflow: { name: "Linked issue" } } } };
const failedNode = { __typename: "CheckRun", databaseId: 40, name: "late", status: "COMPLETED", conclusion: "FAILURE", checkSuite: { databaseId: 41, app: { slug: "github-actions" }, workflowRun: { databaseId: 400, event: "pull_request", workflow: { name: "Mac" } } } };
const gateNode = (status, conclusion, title, id = 9) => ({ __typename: "CheckRun", databaseId: id, name: gate.GATE, status, conclusion, title, checkSuite: { databaseId: 90, app: { slug: "github-actions" }, workflowRun: null } });

function graphNode({ number = 1, state = "OPEN", isDraft = false, head = sha(number), labels = [], contexts = [conventionsNode, greptileNode, linkedNode], hasNextPage = false, oid, updatedAt = new Date().toISOString(), suites = [], autoMerge = false, base = "main", body = "Closes #12", closing = [12], closingTotal } = {}) {
  return {
    number,
    updatedAt,
    state,
    isDraft,
    headRefOid: head,
    baseRefName: base,
    body,
    baseRepository: { defaultBranchRef: { name: "main" } },
    closingIssuesReferences: { totalCount: closingTotal === undefined ? closing.length : closingTotal, nodes: closing.map((issue) => ({ number: issue })) },
    autoMergeRequest: autoMerge ? { enabledAt: updatedAt } : null,
    labels: { totalCount: labels.length + 2, nodes: ["vouch:trusted", "land", ...labels].map((name) => ({ name })) },
    commits: { nodes: [{ commit: { oid: oid || head, checkSuites: { totalCount: suites.length, nodes: suites }, statusCheckRollup: { contexts: { pageInfo: { hasNextPage, endCursor: "c" }, nodes: contexts } } } }] },
  };
}

function fakeGithub({ pulls = {}, sweepPages = [], listPages, pages = {}, issues = {}, issueError = null, pullError = null } = {}) {
  const calls = [];
  const sweepQueue = [...sweepPages];
  const open = new Map([...sweepPages.flatMap(({ nodes }) => nodes), ...Object.values(pulls)].filter(Boolean).map((pull) => [pull.number, pull]));
  const index = listPages || [[...open.values()].filter((pull) => pull.state === "OPEN")];
  return {
    calls,
    graphql: async (query, variables) => {
      calls.push({ kind: "graphql", query, variables });
      if (query.includes("issueOrPullRequest")) {
        if (issueError) throw issueError;
        const repository = {};
        const errors = [];
        for (const [, alias, number] of query.matchAll(/(i\d+): issueOrPullRequest\(number: (\d+)\)/g)) {
          const kind = issues[number];
          repository[alias] = kind ? { __typename: kind } : null;
          if (!kind) errors.push({ type: "NOT_FOUND", path: ["repository", alias], message: `Could not resolve to an issue or pull request with the number of ${number}.` });
        }
        if (errors.length) throw Object.assign(new Error(errors[0].message), { errors, data: { repository } });
        return { repository };
      }
      if (query.includes("pullRequest(number")) {
        if (pullError) throw pullError;
        if (variables.after && pages[variables.number]) return { repository: { pullRequest: pages[variables.number] } };
        return { repository: { pullRequest: pulls[variables.number] || null } };
      }
      if (query.includes("field: CREATED_AT")) {
        const page = Number(variables.cursor || "0");
        const nodes = index[page];
        const endCursor = String(page + 1);
        return { repository: { pullRequests: { pageInfo: { hasNextPage: page + 1 < index.length, endCursor }, nodes } } };
      }
      const page = sweepQueue.shift();
      if (!page) throw new Error("unexpected sweep query");
      return { repository: { pullRequests: { pageInfo: { hasNextPage: page.more || false, endCursor: "p" }, nodes: page.nodes } } };
    },
    rest: {
      checks: {
        create: async (params) => (calls.push({ kind: "create", params }), { data: { id: 101 } }),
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
const writes = (github) => github.calls.filter((call) => call.kind === "create" || call.kind === "update");

test("a pull request event writes the gate on its head", async () => {
  const github = fakeGithub({ pulls: { 5: graphNode({ number: 5 }) } });
  await gate.run({ github, context: { repo: REPO, eventName: "pull_request_target", payload: { pull_request: { number: 5, head: { sha: sha(5) } } } }, core: null });
  const [create] = writes(github);
  assert.equal(create.params.head_sha, sha(5));
  assert.equal(create.params.name, "Land gate");
  assert.equal(create.params.conclusion, "success");
});

test("two open PRs on one head share the strictest verdict, so a hold on either holds both", async () => {
  const github = fakeGithub({ pulls: { 5: graphNode({ number: 5, head: sha(7) }), 6: graphNode({ number: 6, head: sha(7), labels: ["hold"] }) } });
  await gate.gateHead(github, REPO, sha(7), [5], null);
  const [create] = writes(github);
  assert.equal(create.params.conclusion, "failure");
  assert.match(create.params.output.summary, /#6: On hold/);
  const mergedHead = fakeGithub({ pulls: { 5: graphNode({ number: 5, head: sha(7) }), 6: graphNode({ number: 6, head: sha(7), base: "stack/a", closing: [] }) } });
  await gate.gateHead(mergedHead, REPO, sha(7), [5], null);
  assert.match(writes(mergedHead)[0].params.output.summary, /#6: Closes no issue/);
});

test("a failed metadata read after an edit replaces the old green on the same head and fails the run", async () => {
  const head = sha(5);
  const oldGreen = graphNode({ number: 5, contexts: [conventionsNode, greptileNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] });
  const github = fakeGithub({ pulls: { 5: oldGreen }, pullError: new Error("metadata unavailable") });
  const payload = { action: "edited", pull_request: { number: 5, head: { sha: head } } };
  await assert.rejects(gate.run({ github, context: { repo: REPO, eventName: "pull_request_target", payload }, core: null }), /metadata unavailable/);
  assert.equal(github.calls[0].kind, "create");
  assert.deepEqual(writes(github).map(({ params }) => [params.head_sha, params.status]), [[head, "in_progress"]]);
  const edited = fakeGithub({ pulls: { 5: graphNode({ number: 5, closing: [] }) } });
  await gate.run({ github: edited, context: { repo: REPO, eventName: "pull_request_target", payload }, core: null });
  const [, update] = writes(edited);
  assert.equal(update.params.check_run_id, 101);
  assert.equal(update.params.conclusion, "failure");
});

test("an event re-reads the PR, so a verdict is never written for a head the PR left", async () => {
  const github = fakeGithub({ pulls: { 5: graphNode({ number: 5, head: sha(8) }) } });
  await gate.gateHead(github, REPO, sha(5), [5], null);
  assert.deepEqual(writes(github), []);
});

test("a failed dispatch read only marks pending after GitHub identifies the head as an open PR", async () => {
  const context = { repo: REPO, eventName: "workflow_dispatch", payload: {} };
  for (const matches of [true, false]) {
    const github = fakeGithub({ pullError: new Error("metadata unavailable") });
    github.rest.pulls = { get: async () => ({ data: { state: "open", head: { sha: matches ? sha(5) : sha(6) } } }) };
    await assert.rejects(gate.run({ github, context, core: null, sha: sha(5), numbers: "5" }), /metadata unavailable/);
    assert.deepEqual(writes(github).map(({ params }) => [params.head_sha, params.status]), matches ? [[sha(5), "in_progress"]] : []);
  }
});

test("a pending verdict updates the open gate run instead of adding one", async () => {
  const github = fakeGithub({ pulls: { 1: graphNode({ contexts: [conventionsNode, gateNode("IN_PROGRESS", null, "Waiting: x", 77)] }) } });
  await gate.gateHead(github, REPO, sha(1), [1], null);
  const [update] = writes(github);
  assert.equal(update.kind, "update");
  assert.equal(update.params.check_run_id, 77);
  assert.equal(update.params.status, "in_progress");
  assert.equal(update.params.conclusion, undefined);
});

test("an unchanged verdict writes nothing, which keeps the token's budget", async () => {
  const github = fakeGithub({ pulls: { 1: graphNode({ contexts: [conventionsNode, greptileNode, linkedNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] }) } });
  await gate.gateHead(github, REPO, sha(1), [1], null);
  assert.deepEqual(writes(github), []);
});

test("a closed pull request is left alone", async () => {
  const github = fakeGithub({ pulls: { 1: graphNode({ state: "MERGED" }) } });
  await gate.gateHead(github, REPO, sha(1), [1], null);
  assert.deepEqual(writes(github), []);
});

test("checks past the first page are read before judging", async () => {
  const github = fakeGithub({ pulls: { 1: graphNode({ hasNextPage: true }) }, pages: { 1: graphNode({ contexts: [failedNode] }) } });
  const pull = await gate.readPull(github, REPO, 1);
  assert.equal(gate.evaluate(pull).state, "failure");
  assert.equal(github.calls.filter((call) => call.kind === "graphql")[1].variables.after, "c");
});

test("a head that moved between pages is never read as complete", async () => {
  const moved = fakeGithub({ pulls: { 1: graphNode({ head: sha(2), oid: sha(3) }) } });
  assert.equal((await gate.readPull(moved, REPO, 1)).complete, false);
  const mid = fakeGithub({ pulls: { 1: graphNode({ hasNextPage: true }) }, pages: { 1: graphNode({ head: sha(4) }) } });
  assert.equal((await gate.readPull(mid, REPO, 1)).complete, false);
  await gate.gateHead(mid, REPO, sha(1), [1], null);
  assert.deepEqual(writes(mid), []);
});

test("a later page uses the live closing references when the PR keeps its head", async () => {
  const github = fakeGithub({ pulls: { 1: graphNode({ hasNextPage: true }) }, pages: { 1: graphNode({ contexts: [], closing: [] }) } });
  await gate.gateHead(github, REPO, sha(1), [1], null);
  assert.equal(writes(github)[0].params.conclusion, "failure");
  assert.match(writes(github)[0].params.output.summary, /Closes no issue/);
});

test("a shared head waits for unread siblings and fails if a later sibling closes no issue", async () => {
  const head = sha(1);
  const pulls = { 1: graphNode(), 2: graphNode({ number: 2, head, closing: [] }) };
  const github = fakeGithub({ pulls, listPages: [[pulls[1]], [pulls[2]]] });
  await gate.gateHead(github, REPO, head, [1], null);
  assert.equal(writes(github)[0].params.conclusion, "failure");
  assert.match(writes(github)[0].params.output.summary, /#2: Closes no issue/);
  const incomplete = fakeGithub({ pulls, listPages: [[pulls[1]], ...Array.from({ length: 19 }, () => []), [pulls[2]]] });
  await gate.gateHead(incomplete, REPO, head, [1], null);
  assert.equal(writes(incomplete)[0].params.status, "in_progress");
  assert.match(writes(incomplete)[0].params.output.summary, /Couldn't read every PR sharing this head/);
  const missing = fakeGithub({ pulls: { 1: graphNode() }, listPages: [[pulls[1], pulls[2]]] });
  await gate.gateHead(missing, REPO, head, [1], null);
  assert.equal(writes(missing)[0].params.status, "in_progress");
  assert.match(writes(missing)[0].params.output.summary, /Couldn't read every PR sharing this head/);
  for (const sibling of [graphNode({ number: 2, head, state: "CLOSED" }), graphNode({ number: 2, head: sha(3) })]) {
    const moved = fakeGithub({ pulls: { 1: pulls[1], 2: sibling }, listPages: [[pulls[1], pulls[2]]] });
    await gate.gateHead(moved, REPO, head, [1], null);
    assert.equal(writes(moved)[0].params.conclusion, "success");
  }
});

test("a fork's run, which lists no pull requests, is found by its head", async () => {
  const github = fakeGithub({ pulls: { 4: graphNode({ number: 4 }) } });
  const context = { repo: REPO, eventName: "workflow_run", payload: { workflow_run: { head_sha: sha(4), pull_requests: [] } } };
  await gate.run({ github, context, core: null });
  assert.equal(writes(github)[0].params.head_sha, sha(4));
  assert.equal(writes(github)[0].params.conclusion, "success");
});

test("the sweep writes nothing itself: it hands each changed head to a run serialized with that head's events", async () => {
  const github = fakeGithub({
    sweepPages: [{ nodes: [graphNode({ number: 1, contexts: [conventionsNode, greptileNode, linkedNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] }), graphNode({ number: 2, labels: ["hold"] }), graphNode({ number: 3, hasNextPage: true })] }],
  });
  const dispatched = [];
  await gate.sweep(github, REPO, null, { dispatch: async (head) => dispatched.push(head) });
  assert.deepEqual(dispatched, [sha(2), sha(3)]);
  assert.deepEqual(writes(github), []);
});

test("a scheduled run dispatches land.yml on the default branch with the head, and a dispatched run gates only that head", async () => {
  const github = fakeGithub({ sweepPages: [{ nodes: [graphNode({ number: 2, labels: ["hold"] })] }], pulls: { 2: graphNode({ number: 2, labels: ["hold"] }) } });
  const dispatches = [];
  github.rest.actions = { createWorkflowDispatch: async (params) => dispatches.push(params) };
  await gate.run({ github, context: { repo: REPO, eventName: "schedule", payload: { repository: { default_branch: "main" } } }, core: null });
  assert.deepEqual(dispatches, [{ owner: "o", repo: "r", workflow_id: "land.yml", ref: "main", inputs: { sha: sha(2), numbers: "2" } }]);
  await gate.run({ github, context: { repo: REPO, eventName: "workflow_dispatch", payload: {} }, core: null, sha: sha(2) });
  assert.equal(writes(github)[0].params.head_sha, sha(2));
  await assert.rejects(gate.run({ github, context: { repo: REPO, eventName: "workflow_dispatch", payload: {} }, core: null, sha: "main; echo" }), /isn't a commit id/);
});

test("greptile-waived also clears a failed or running Greptile check, never another check", () => {
  for (const options of [{ conclusion: "FAILURE" }, { status: "IN_PROGRESS", conclusion: "" }]) {
    assert.equal(evalGate({ contexts: [conventions(), greptile(options)], labels: [gate.GREPTILE_WAIVED] }).state, "success", JSON.stringify(options));
  }
  assert.equal(evalGate({ contexts: [conventions(), greptile(), run("Mac", "build", { conclusion: "FAILURE" })], labels: [gate.GREPTILE_WAIVED] }).state, "failure");
});

test("the sweep reads a sweep row's rollup only when it belongs to the head", () => {
  assert.equal(gate.pullFromSweepNode(graphNode({ head: sha(1), oid: sha(2) })), null);
  assert.equal(gate.pullFromSweepNode(graphNode({ hasNextPage: true })), null);
  assert.equal(gate.pullFromSweepNode(graphNode()).complete, true);
});

test("one head the sweep can't hand off doesn't stop the rest, and the run still fails", async () => {
  const github = fakeGithub({ sweepPages: [{ nodes: [graphNode({ number: 1, labels: ["hold"] }), graphNode({ number: 2, labels: ["hold"] })] }] });
  const dispatched = [];
  const dispatch = async (head) => {
    if (head === sha(1)) throw new Error("boom");
    dispatched.push(head);
  };
  await assert.rejects(gate.sweep(github, REPO, null, { dispatch }), /#1: boom/);
  assert.deepEqual(dispatched, [sha(2)]);
});

test("the sweep stops at PRs quiet for days but still gates any with auto-merge on", async () => {
  const now = Date.parse("2026-11-30T12:00:00Z");
  const old = new Date(now - (gate.SWEEP_DAYS + 1) * 24 * 60 * 60 * 1000).toISOString();
  const github = fakeGithub({
    sweepPages: [{ more: true, nodes: [graphNode({ number: 1, labels: ["hold"], updatedAt: new Date(now).toISOString() }), graphNode({ number: 2, labels: ["hold"], updatedAt: old })] }],
    listPages: [[{ number: 1, headRefOid: sha(1), autoMergeRequest: { enabledAt: old } }, { number: 2, headRefOid: sha(2), autoMergeRequest: null }, { number: 6, headRefOid: sha(6), autoMergeRequest: { enabledAt: old } }, { number: 7, headRefOid: sha(7), autoMergeRequest: { enabledAt: old } }]],
    pulls: { 6: graphNode({ number: 6, labels: ["hold"], updatedAt: old }), 7: graphNode({ number: 7, updatedAt: old, contexts: [conventionsNode, greptileNode, linkedNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] }) },
  });
  const dispatched = [];
  await gate.sweep(github, REPO, null, { now, dispatch: async (head) => dispatched.push(head) });
  assert.deepEqual(dispatched, [sha(1), sha(6)]);
});

test("the sweep checks older siblings before keeping an existing green verdict", async () => {
  const head = sha(1);
  const recent = graphNode({ number: 1, contexts: [conventionsNode, greptileNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] });
  const older = graphNode({ number: 2, head, base: "stack/a", closing: [], updatedAt: "2026-01-01T00:00:00Z" });
  const github = fakeGithub({ sweepPages: [{ nodes: [recent] }], pulls: { 2: older }, listPages: [[recent, older]] });
  const dispatched = [];
  await gate.sweep(github, REPO, null, { dispatch: async (sha, numbers) => dispatched.push([sha, numbers]) });
  assert.deepEqual(dispatched, [[head, [1, 2]]]);
});

test("a head waits until Vouch has labelled its author", () => {
  assert.match(evalGate({ contexts: green(), trusted: false }).reasons.join("\n"), /Vouch hasn't labelled/);
  assert.equal(evalGate({ contexts: green(), trusted: false }).state, "pending");
});

test("a skipped Conventions run never stands in for one that passed", () => {
  const verdict = evalGate({ contexts: [conventions({ conclusion: "SKIPPED" }), greptile()] });
  assert.equal(verdict.state, "failure");
  assert.match(verdict.reasons.join("\n"), /Conventions didn't run/);
});

test("a workflow that failed before any job ran fails the gate, and a startup failure points at its run without guessing why", () => {
  const suites = [{ id: 77, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: "github-actions", workflow: "Mac", event: "pull_request", hasRun: true, runId: 4242 }];
  const verdict = evalGate({ contexts: green(), suites });
  assert.equal(verdict.state, "failure");
  assert.match(verdict.reasons.join("\n"), /Mac didn't start \(run 4242: a workflow file error or an Actions policy can stop a run before its jobs\)/);
  const cancelled = evalGate({ contexts: green(), suites: [{ ...suites[0], conclusion: "CANCELLED" }] });
  assert.match(cancelled.reasons.join("\n"), /Mac \(no jobs ran\)/);
  assert.equal(gate.normalizeSuite({ databaseId: 5, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: { slug: "github-actions" }, workflowRun: { databaseId: 4242, event: "pull_request", workflow: { name: "Mac" } } }).runId, 4242);
});

test("only the newest run of each workflow counts, so a job renamed in a re-run drops its old failure", () => {
  const old = run("Mac", "build (old name)", { id: 300, suiteId: 30, conclusion: "FAILURE" });
  const renamed = run("Mac", "build", { id: 400, suiteId: 40 });
  assert.equal(evalGate({ contexts: [...green(), old, renamed] }).state, "success");
  assert.equal(evalGate({ contexts: [...green(), old] }).state, "failure");
});

test("PRs sharing a head on different sweep pages are judged together", async () => {
  const github = fakeGithub({ sweepPages: [{ more: true, nodes: [graphNode({ number: 1, head: sha(9), contexts: [conventionsNode, greptileNode, linkedNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] })] }, { nodes: [graphNode({ number: 2, head: sha(9), labels: ["hold"] })] }] });
  const dispatched = [];
  await gate.sweep(github, REPO, null, { dispatch: async (head) => dispatched.push(head) });
  assert.deepEqual(dispatched, [sha(9)]);
});

test("a dispatched run gates the PRs the sweep named, so a fork PR the commit lookup misses is still found", async () => {
  const github = fakeGithub({ pulls: { 8: graphNode({ number: 8, head: sha(8), labels: ["hold"] }) } });
  await gate.run({ github, context: { repo: REPO, eventName: "workflow_dispatch", payload: {} }, core: null, sha: sha(8), numbers: "8" });
  assert.equal(writes(github)[0].params.head_sha, sha(8));
  assert.deepEqual(gate.parseNumbers("3,41"), [3, 41]);
  assert.deepEqual(gate.parseNumbers(""), []);
  for (const bad of ["3;4", "-1", "1,,2", "x"]) assert.throws(() => gate.parseNumbers(bad), undefined, bad);
});

test("a Land gate check is recognised whichever suite GitHub put it in", () => {
  const inSuite = run("Conventions", gate.GATE, { id: 900, status: "IN_PROGRESS", conclusion: "", title: "Waiting: x" });
  assert.equal(gate.latestGateRun([inSuite]).id, 900);
  assert.equal(evalGate({ contexts: [...green(), inSuite] }).state, "success");
});

test("a PR lands only after its author opts in with the land label, and hold still overrides", () => {
  const verdict = gate.evaluate({ contexts: green(), issue: LINKED, labels: ["vouch:trusted"] });
  assert.equal(verdict.state, "failure");
  assert.match(verdict.reasons.join("\n"), /adds the `land` label/);
  assert.equal(gate.evaluate({ contexts: green(), issue: LINKED, labels: ["vouch:trusted", gate.LAND] }).state, "success");
  assert.equal(gate.evaluate({ contexts: green(), issue: LINKED, labels: ["vouch:trusted", gate.LAND, gate.HOLD] }).state, "failure");
  assert.ok(gate.LABEL_SPECS.some((spec) => spec.name === gate.LAND));
});

test("adding or removing the land label re-runs the gate", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  assert.ok(land.includes(`"${gate.LAND}"`));
});


test("the gate checks the closing issue itself, so an old Linked issue pass on the head doesn't outlive a description that dropped its Closes", async () => {
  const github = fakeGithub({ pulls: { 5: graphNode({ number: 5, body: "No reference any more", closing: [] }) } });
  await gate.gateHead(github, REPO, sha(5), [5], null);
  const [create] = writes(github);
  assert.equal(create.params.conclusion, "failure");
  assert.match(create.params.output.summary, /Closes no issue: open one first, then put `Closes #<issue>` in the PR description/);
});

test("a Linked issue workflow that never started on the head no longer holds the gate", async () => {
  const github = fakeGithub({ pulls: { 5: graphNode({ number: 5, contexts: [conventionsNode, greptileNode] }) } });
  await gate.gateHead(github, REPO, sha(5), [5], null);
  assert.equal(writes(github)[0].params.conclusion, "success");
  const suites = [{ databaseId: 77, status: "COMPLETED", conclusion: "STARTUP_FAILURE", app: { slug: "github-actions" }, workflowRun: { databaseId: 4242, event: "pull_request_target", workflow: { name: "Linked issue" } } }];
  const startup = fakeGithub({ pulls: { 5: graphNode({ number: 5, contexts: [conventionsNode, greptileNode], suites }) } });
  await gate.gateHead(startup, REPO, sha(5), [5], null);
  assert.equal(writes(startup)[0].params.conclusion, "failure");
  assert.match(writes(startup)[0].params.output.summary, /Linked issue didn't start \(run 4242/);
});

test("a stacked PR's own Closes references count only when they name an issue here, not a pull request or a missing number", async () => {
  const stacked = (body) => graphNode({ number: 5, base: "stack/a", closing: [], body });
  const verdictFor = async (body, options = {}) => {
    const github = fakeGithub({ pulls: { 5: stacked(body) }, issues: { 12: "Issue", 13: "PullRequest" }, ...options });
    await gate.gateHead(github, REPO, sha(5), [5], null);
    return writes(github)[0].params;
  };
  assert.equal((await verdictFor("Fixes: #14\nCloses #12")).conclusion, "success");
  const refused = await verdictFor("Closes #13, resolves #14");
  assert.equal(refused.conclusion, "failure");
  assert.match(refused.output.summary, /based on `stack\/a`, where GitHub links none.*#13 is a pull request.*#14 doesn't exist/s);
  assert.equal((await verdictFor("refs #12, closes#12")).conclusion, "failure");
  const vouch = require("../vouch/vouch.cjs");
  for (const body of ["Closes #12, fixes: #3\nResolved #12\nFIXED #40", "prefixes #5 and closes#6 and refs #7 and fix\n#8"]) assert.deepEqual(gate.closingIssueNumbers(body), vouch.closingIssueNumbers(body));
  const unread = await verdictFor("Closes #12", { issueError: Object.assign(new Error("Server Error"), { status: 502 }) });
  assert.equal(unread.status, "in_progress");
  assert.match(unread.output.summary, /Couldn't check which issue it closes: Server Error/);
  const untyped = await verdictFor("Closes #12", { issues: { 12: "Unknown" } });
  assert.equal(untyped.status, "in_progress");
  assert.match(untyped.output.summary, /Couldn't check which issue it closes/);
});

test("closing references GitHub counts but the gate can't read never pass, and a closing reference a stacked PR names is read only once per run", async () => {
  const hidden = fakeGithub({ pulls: { 5: graphNode({ number: 5, closing: [], closingTotal: 2 }) } });
  await gate.gateHead(hidden, REPO, sha(5), [5], null);
  assert.equal(writes(hidden)[0].params.conclusion, "failure");
  assert.match(writes(hidden)[0].params.output.summary, /GitHub counts 2 closing issue\(s\) the gate couldn't read/);
  const stacked = (number) => graphNode({ number, head: sha(7), base: "stack/a", closing: [], body: number === 6 ? "Docs only" : "Closes #12" });
  const github = fakeGithub({ pulls: { 5: stacked(5), 6: stacked(6) }, issues: { 12: "Issue" } });
  await gate.gateHead(github, REPO, sha(7), [5], null);
  assert.equal(writes(github)[0].params.conclusion, "failure");
  assert.match(writes(github)[0].params.output.summary, /#6: Closes no issue/);
  assert.doesNotMatch(writes(github)[0].params.output.summary, /#5: Closes no issue/);
  const many = Array.from({ length: 25 }, (_, index) => `Closes #${100 + index}`).join("\n");
  const capped = fakeGithub({ pulls: { 5: graphNode({ number: 5, base: "stack/a", closing: [], body: many }) } });
  await gate.gateHead(capped, REPO, sha(5), [5], null);
  assert.equal(writes(capped)[0].params.conclusion, "failure");
  assert.match(writes(capped)[0].params.output.summary, /only the first 20 were checked/);
  assert.equal(capped.calls.filter((call) => call.kind === "graphql" && call.query.includes("issueOrPullRequest")).length, 1);
});

test("the sweep judges a stacked PR's closing references the way its own run does, so it doesn't re-dispatch an unchanged head", async () => {
  const done = graphNode({ number: 5, base: "stack/a", closing: [], body: "Closes #12", contexts: [conventionsNode, greptileNode, gateNode("COMPLETED", "SUCCESS", "Ready to land")] });
  const github = fakeGithub({ sweepPages: [{ nodes: [done] }], issues: { 12: "Issue" } });
  const dispatched = [];
  await gate.sweep(github, REPO, null, { dispatch: async (head) => dispatched.push(head) });
  assert.deepEqual(dispatched, []);
});

test("an edited description, title or base re-runs the gate, which now checks the closing issue", () => {
  const land = fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8");
  assert.match(land, /pull_request_target:\n {4}types: \[[^\]]*\bedited\b[^\]]*\]/);
  assert.ok(!fs.existsSync(path.join(WORKFLOWS, "linked-issue.yml")), "the gate replaced the Linked issue workflow");
});

const PRIVILEGED_TRIGGERS = ["pull_request_target", "workflow_run", "issue_comment", "issues", "check_run", "check_suite", "pull_request_review", "pull_request_review_comment", "discussion_comment"];
const ACTION_PINS = {
  "actions/checkout": "3d3c42e5aac5ba805825da76410c181273ba90b1",
  "actions/github-script": "ed597411d8f924073f98dfc5c65a23a2325f34cd",
  "actions/create-github-app-token": "64ab729a6294000f5aa4a4bc0b73d1f32bc45510",
};
const DEFAULT_BRANCH_REF = "${{ github.event.repository.default_branch }}";
const metadataScript = (name, file, method, args = "") =>
  `const ${name} = require(\`\${process.env.GITHUB_WORKSPACE}/.github/${file}.cjs\`);\nawait ${name}.${method}({ github, context, core${args} });`;
const LAND_INPUTS = { LAND_SHA: "${{ inputs.sha }}", LAND_NUMBERS: "${{ inputs.numbers }}" };
const VOUCH_TOKEN = "${{ steps.writer.outputs.token || github.token }}";
const METADATA_SCRIPTS = {
  "land.yml": {
    evaluate: [[metadataScript("gate", "land/gate", "run", ", sha: process.env.LAND_SHA, numbers: process.env.LAND_NUMBERS"), LAND_INPUTS]],
    sweep: [[metadataScript("gate", "land/gate", "run")]],
  },
  "cla.yml": { cla: [[metadataScript("cla", "cla/cla", "run")]], sign: [[metadataScript("cla", "cla/cla", "run")]] },
  "stale.yml": { stale: [[metadataScript("stale", "stale/stale", "run")]] },
  "vouch-check-pr.yml": { vouch: [[metadataScript("vouch", "vouch/vouch", "run")]] },
  "vouch-manage.yml": {
    manage: [[metadataScript("vouch", "vouch/vouch", "manage")]],
    sweep: [[metadataScript("vouch", "vouch/vouch", "listChanged")]],
  },
  "engine-command.yml": { engine: [[metadataScript("engine", "vouch/engine", "engineCommand")]] },
  "engine-store.yml": {
    store: [
      [metadataScript("engine", "vouch/engine", "engineStoreTarget")],
      [metadataScript("engine", "vouch/engine", "engineStoredComment"), { PR: "${{ steps.who.outputs.pr }}", STORED: "${{ runner.temp }}/store/stored.json" }],
    ],
  },
};
const ENGINE_TOKEN_INPUTS = {
  "app-id": "${{ vars.ENGINE_CI_APP_ID }}",
  "private-key": "${{ secrets.ENGINE_CI_APP_KEY }}",
  owner: "${{ github.repository_owner }}",
  repositories: "${{ vars.ENGINES_REPO_NAME || 'engines' }}",
  "permission-contents": "write",
};
const VOUCH_TOKEN_INPUTS = {
  "app-id": "${{ vars.VOUCH_APP_ID }}",
  "private-key": "${{ secrets.VOUCH_APP_PRIVATE_KEY }}",
  owner: "${{ github.repository_owner }}",
  repositories: "${{ github.event.repository.name }}",
  "permission-contents": "write",
  "permission-issues": "write",
};
const ENGINE_STORE_RUN = 'scripts/engine/ci/store-pr-engines.sh --run "$RUN_ID" --attempt "$ATTEMPT" --pr "$PR" --head "$HEAD" --engines "$ENGINES" --work "$RUNNER_TEMP/store"';
const STEP_KEYS = ["id", "name", "if", "env", "uses", "with", "run"];
const hasOnlyKeys = (value, allowed) => Object.keys(value || {}).every((key) => allowed.includes(key));
const matchesInputs = (value, expected) => hasOnlyKeys(value, Object.keys(expected)) && Object.entries(expected).every(([key, val]) => value?.[key] === val);

function triggersOf(doc) {
  const on = doc.on;
  if (typeof on === "string") return [on];
  if (Array.isArray(on)) return on;
  return Object.keys(on || {});
}

function privilegeProblems(file, doc) {
  const problems = [];
  const flag = (job, what) => problems.push(`${file} ${job}: ${what}`);
  const explicit = (permissions) => permissions && typeof permissions === "object" && !Array.isArray(permissions) && Object.values(permissions).every((level) => ["read", "write", "none"].includes(level));
  if (!explicit(doc.permissions)) flag("(workflow)", `top-level permissions ${JSON.stringify(doc.permissions)} aren't an explicit list`);
  if (doc.env || doc.defaults) flag("(workflow)", "changes the execution environment");
  for (const [name, job] of Object.entries(doc.jobs || {})) {
    if (job.uses) {
      flag(name, "calls a reusable workflow, which this check can't see into");
      continue;
    }
    if (job.permissions !== undefined && !explicit(job.permissions)) flag(name, `permissions ${JSON.stringify(job.permissions)} aren't an explicit list`);
    if (job.container || job.services || job.defaults || job.env || job.strategy || typeof job["runs-on"] !== "string" || job["runs-on"].includes("${{")) flag(name, "changes the execution environment");
    const engineStore = file === "engine-store.yml" && name === "store";
    const vouchManage = file === "vouch-manage.yml" && name === "manage";
    if (vouchManage && job.environment !== "vouch-management") flag(name, "doesn't use the vouch-management environment");
    let trustedCheckout = false;
    for (const [index, step] of (job.steps || []).entries()) {
      const label = step.name || step.id || `step ${index + 1}`;
      if (!hasOnlyKeys(step, STEP_KEYS)) flag(name, `${label} changes how the step executes`);
      if (step.run !== undefined) {
        const storeEnv = ["GH_TOKEN", "ENGINES_TOKEN", "AGE_IDENTITY", "RUN_ID", "ATTEMPT", "PR", "HEAD", "ENGINES"];
        if (!engineStore || !trustedCheckout || step.run !== ENGINE_STORE_RUN || !hasOnlyKeys(step.env, storeEnv) || step.uses || step.with) flag(name, `${label} runs an unreviewed shell command`);
        continue;
      }
      const [action] = String(step.uses).split("@");
      if (!Object.hasOwn(ACTION_PINS, action) || step.uses !== `${action}@${ACTION_PINS[action]}`) flag(name, `${label} doesn't use a reviewed action pin`);
      const inputs = step.with || {};
      if (action === "actions/checkout") {
        const paths = String(inputs["sparse-checkout"] || "").trim();
        trustedCheckout = !step.if && !step.env && inputs.ref === DEFAULT_BRANCH_REF && inputs["persist-credentials"] === false &&
          hasOnlyKeys(inputs, ["ref", "persist-credentials", "sparse-checkout"]) &&
          ([".github", ".github/land"].includes(paths) || (engineStore && paths === ".github\nscripts/engine/ci"));
        if (!trustedCheckout) flag(name, `${label} doesn't check out the default branch with reviewed inputs`);
      }
      if (action === "actions/github-script") {
        const scripts = METADATA_SCRIPTS[file]?.[name] || [];
        const reviewed = scripts.some(([script, env = {}]) => String(inputs.script || "").trim() === script && matchesInputs(step.env, env));
        const allowed = ["script", "retries", "retry-exempt-status-codes"];
        if (vouchManage) allowed.push("github-token");
        if (!trustedCheckout || !reviewed || !hasOnlyKeys(inputs, allowed) || (vouchManage && inputs["github-token"] !== VOUCH_TOKEN)) flag(name, `${label} doesn't call a checked-out metadata entry point with reviewed inputs`);
      }
      if (action === "actions/create-github-app-token") {
        const reviewed = (engineStore && step.id === "token" && step.if === "steps.who.outputs.store == 'true'" && matchesInputs(inputs, ENGINE_TOKEN_INPUTS)) ||
          (vouchManage && step.id === "writer" && step.if === "vars.VOUCH_APP_ID != ''" && matchesInputs(inputs, VOUCH_TOKEN_INPUTS));
        if (!reviewed || !trustedCheckout || step.env) flag(name, `${label} requests an App token outside the reviewed scope`);
      }
    }
  }
  return problems;
}

test("every job an event from a pull request, comment, issue, check or another run can start runs only default-branch code, through pinned allowed actions, with declared permissions", () => {
  const workflows = fs
    .readdirSync(WORKFLOWS)
    .filter((name) => /\.ya?ml$/.test(name))
    .map((file) => ({ file, doc: YAML.parse(fs.readFileSync(path.join(WORKFLOWS, file), "utf8")) }))
    .filter(({ doc }) => triggersOf(doc).some((trigger) => PRIVILEGED_TRIGGERS.includes(trigger)));
  for (const file of ["land.yml", "cla.yml", "stale.yml", "vouch-check-pr.yml", "vouch-manage.yml", "engine-command.yml", "engine-store.yml"]) assert.ok(workflows.some((workflow) => workflow.file === file), file);
  assert.deepEqual(workflows.flatMap(({ file, doc }) => privilegeProblems(file, doc)), []);
  const docs = Object.fromEntries(workflows.map(({ file, doc }) => [file, doc]));
  const vouchSweep = { contents: "read", issues: "write", "pull-requests": "write", actions: "write", statuses: "write", checks: "read" };
  const permissions = {
    "land.yml": {
      evaluate: { checks: "write", issues: "read", "pull-requests": "read", statuses: "read", contents: "read" },
      sweep: { actions: "write", checks: "read", issues: "write", "pull-requests": "read", statuses: "read", contents: "read" },
    },
    "cla.yml": { cla: { contents: "write", "pull-requests": "write" }, sign: { actions: "write", contents: "write", "pull-requests": "write" } },
    "stale.yml": { stale: { contents: "read", issues: "write", "pull-requests": "write" } },
    "vouch-check-pr.yml": { vouch: vouchSweep },
    "vouch-manage.yml": { manage: { contents: "write", issues: "write" }, sweep: vouchSweep },
    "engine-command.yml": { engine: { contents: "read", issues: "write", "pull-requests": "write", actions: "write", statuses: "write" } },
    "engine-store.yml": { store: { contents: "read", actions: "write", "pull-requests": "write", statuses: "read" } },
  };
  for (const { file, doc } of workflows) {
    const effective = Object.fromEntries(Object.entries(doc.jobs).map(([name, job]) => [name, job.permissions || doc.permissions]));
    assert.deepEqual(effective, permissions[file], file);
  }
  assert.match(docs["cla.yml"].jobs.sign.if, /^github\.event_name == 'issue_comment' &&/);
});

test("the privilege check catches a head checkout, an unpinned or unknown action, a module from the PR, a downloaded artifact and undeclared permissions", () => {
  const job = (steps, extra = {}) => ({ "runs-on": "blacksmith-2vcpu-ubuntu-2404", permissions: { contents: "read" }, steps, ...extra });
  const checkout = (inputs = {}) => ({ uses: "actions/checkout@3d3c42e5aac5ba805825da76410c181273ba90b1", with: { ref: DEFAULT_BRANCH_REF, "persist-credentials": false, "sparse-checkout": ".github", ...inputs } });
  const script = (text) => ({ uses: "actions/github-script@ed597411d8f924073f98dfc5c65a23a2325f34cd", with: { script: text } });
  const call = script("const gate = require(`${process.env.GITHUB_WORKSPACE}/.github/land/gate.cjs`);\nawait gate.run({ github, context, core });");
  const doc = {
    permissions: {},
    jobs: {
      ok: job([checkout(), call]),
      head: job([checkout({ ref: "${{ github.event.pull_request.head.sha }}" })]),
      unsafe: job([checkout({ "allow-unsafe-pr-checkout": true })]),
      unpinned: job([{ uses: "actions/checkout@v4", with: { ref: DEFAULT_BRANCH_REF, "persist-credentials": false } }]),
      newPin: job([{ ...checkout(), uses: `actions/checkout@${"1".repeat(40)}` }]),
      unknown: job([checkout(), { uses: "someone/action@3d3c42e5aac5ba805825da76410c181273ba90b1" }]),
      module: job([checkout(), script(call.with.script.replace("/.github/", "/pr/"))]),
      early: job([call, checkout()]),
      skipped: job([{ ...checkout(), if: "false" }, call]),
      env: job([checkout(), { ...call, env: { NODE_OPTIONS: "--require /tmp/code" } }]),
      artifact: job([checkout(), { run: "gh run download \"$RUN\"" }]),
      injected: job([checkout(), { run: "echo ${{ github.event.pull_request.title }}" }]),
      broad: job([checkout()], { permissions: "write-all" }),
    },
  };
  const flagged = new Set(Object.entries(doc.jobs).filter(([, job]) => privilegeProblems("land.yml", { permissions: doc.permissions, jobs: { sweep: job } }).length).map(([name]) => name));
  assert.deepEqual([...flagged].sort(), ["artifact", "broad", "early", "env", "head", "injected", "module", "newPin", "skipped", "unknown", "unpinned", "unsafe"]);
  assert.match(privilegeProblems("x.yml", { permissions: "read-all", jobs: {} }).join("\n"), /top-level permissions/);
  const land = YAML.parse(fs.readFileSync(path.join(WORKFLOWS, "land.yml"), "utf8"));
  const evaluate = land.jobs.evaluate.steps[1];
  const original = evaluate.with.script;
  for (const replacement of [original.replace("/land/gate.cjs", "/cla/cla.cjs"), original.replace("gate.run(", "gate.sweep(")]) {
    evaluate.with.script = replacement;
    assert.match(privilegeProblems("land.yml", land).join("\n"), /evaluate.*reviewed inputs/);
  }
  for (const inputs of [{ "permission-contents": "read", "permission-actions": "write" }, { repositories: "ardia" }]) {
    const store = YAML.parse(fs.readFileSync(path.join(WORKFLOWS, "engine-store.yml"), "utf8"));
    Object.assign(store.jobs.store.steps.find(({ id }) => id === "token").with, inputs);
    assert.match(privilegeProblems("engine-store.yml", store).join("\n"), /App token.*scope/);
  }
  const vouch = YAML.parse(fs.readFileSync(path.join(WORKFLOWS, "vouch-manage.yml"), "utf8"));
  vouch.jobs.manage.steps.find(({ id }) => id === "writer").with["permission-actions"] = "write";
  assert.match(privilegeProblems("vouch-manage.yml", vouch).join("\n"), /App token.*scope/);
});
