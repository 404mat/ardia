const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const crypto = require("node:crypto");
const shepherd = require("./shepherd.cjs");
const appToken = require("./app-token.cjs");

const NOW = Date.parse("2026-11-30T20:00:00Z");
const ago = (minutes) => new Date(NOW - minutes * 60000).toISOString();
const WORKFLOWS = path.resolve(__dirname, "..", "workflows");

function pr(overrides = {}) {
  return {
    number: 7,
    title: "t",
    url: "u",
    updatedAt: ago(45),
    state: "OPEN",
    isDraft: false,
    crossRepo: false,
    branch: "feature",
    head: "a".repeat(40),
    base: "main",
    mergeable: "MERGEABLE",
    author: "mantrakp04",
    autoMerge: true,
    labels: ["vouch:trusted"],
    threads: 0,
    contexts: [],
    complete: true,
    ...overrides,
  };
}

const ok = { state: "success", reasons: [] };
const team = new Set(["mantrakp04"]);

test("a green PR with auto-merge on and nothing open isn't stalled", () => {
  assert.deepEqual(shepherd.stalledReasons(pr(), ok, "main", null, { team }), []);
});

test("each thing that holds a PR is named", () => {
  const reasons = shepherd.stalledReasons(pr({ base: "stack/a", mergeable: "CONFLICTING", threads: 2 }), { state: "failure", reasons: ["Failed: GPUI / GPUI crates"] }, "main", { outcome: "refused", detail: "$.a: both sides set different values" }, { team });
  assert.equal(reasons.length, 4);
  assert.match(reasons[0], /Based on `stack\/a`/);
  assert.match(reasons[1], /Conflicts with .*the JSON merge stopped: \$\.a/);
  assert.match(reasons[2], /2 unresolved review threads/);
  assert.match(reasons[3], /GPUI crates/);
});

test("green without auto-merge is a reason only once the repository allows auto-merge", () => {
  assert.match(shepherd.stalledReasons(pr({ autoMerge: false }), ok, "main", null, { team })[0], /scripts\/agent\/land 7/);
  assert.deepEqual(shepherd.stalledReasons(pr({ autoMerge: false }), ok, "main", null, { team, autoMergeAllowed: false }), []);
});

test("pending checks read as still waiting", () => {
  assert.deepEqual(shepherd.stalledReasons(pr(), { state: "pending", reasons: ["Running: Mac / build"] }, "main", null, { team }), ["Still waiting: Running: Mac / build"]);
});

test("drafts, holds, outsiders and authors outside the team aren't tracked", () => {
  for (const overrides of [{ isDraft: true }, { labels: ["hold"] }, { labels: ["vouch:unvouched"] }, { labels: ["vouch:denounced"] }, { author: "someone" }]) {
    assert.equal(shepherd.stalledReasons(pr({ ...overrides, threads: 3 }), ok, "main", null, { team }), null, JSON.stringify(overrides));
  }
});

test("a PR is flagged after 30 quiet minutes, once per set of reasons", () => {
  const reasons = ["1 unresolved review thread"];
  const key = shepherd.reasonsKey(reasons);
  assert.equal(shepherd.stalledPlan(pr({ updatedAt: ago(10) }), reasons, null, NOW).action, "none");
  const plan = shepherd.stalledPlan(pr(), reasons, null, NOW);
  assert.equal(plan.action, "flag");
  assert.equal(plan.key, key);
  assert.ok(plan.body.startsWith(`${shepherd.STALLED_MARKER} key=${key} -->`));
  assert.match(plan.body, /quiet for 45 min/);
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"] }), reasons, { key }, NOW).action, "none");
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"] }), ["other"], { key }, NOW).action, "flag");
});

test("a flagged PR is cleared as soon as nothing holds it, quiet or not", () => {
  assert.equal(shepherd.stalledPlan(pr({ labels: ["stalled"], updatedAt: ago(1) }), [], null, NOW).action, "clear");
  assert.equal(shepherd.stalledPlan(pr({ updatedAt: ago(1) }), null, { key: "x" }, NOW).action, "clear");
  assert.equal(shepherd.stalledPlan(pr(), [], null, NOW).action, "none");
});

const flake = (overrides = {}) => ({ issue: 5384, workflow: "GPUI", job: "GPUI crates", pattern: "FSEvents watcher timed out", added: "2026-11-25", expires: "2026-12-05", ...overrides });

test("flaky entries need an issue, a workflow, a real pattern and a date at most 14 days out", () => {
  assert.equal(shepherd.validateFlaky([flake()], NOW).active.length, 1);
  assert.equal(shepherd.validateFlaky([flake({ added: "2026-11-01", expires: "2026-11-10" })], NOW).expired.length, 1);
  for (const bad of [{ issue: 0 }, { issue: "5384" }, { workflow: "" }, { job: "" }, { pattern: "x" }, { pattern: "((((((((" }, { expires: "2026-12-30" }, { expires: "soon" }, { expires: "2026-11-20" }]) {
    assert.throws(() => shepherd.validateFlaky([flake(bad)], NOW), undefined, JSON.stringify(bad));
  }
  assert.throws(() => shepherd.validateFlaky({}, NOW));
});

test("the committed flaky list is valid", () => {
  shepherd.validateFlaky(JSON.parse(fs.readFileSync(path.join(__dirname, "flaky.json"), "utf8")), Date.now());
});

test("a flake matches only its own workflow and job", () => {
  const entries = [flake()];
  const log = "2026 test\nerror: FSEvents watcher timed out after 30s\n";
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI crates", log).issue, 5384);
  assert.equal(shepherd.matchFlake(entries, "Mac", "GPUI crates", log), null);
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI attached", log), null);
  assert.equal(shepherd.matchFlake(entries, "GPUI", "GPUI crates", "assertion failed"), null);
  assert.equal(shepherd.matchFlake([flake({ job: undefined })], "GPUI", "anything", log).issue, 5384);
});

const check = (overrides) => ({ kind: "check", id: 1, app: "github-actions", workflow: "GPUI", runId: 99, name: "GPUI crates", status: "COMPLETED", conclusion: "FAILURE", title: "", ...overrides });

test("only failed Actions runs not seen before are examined for flakes, once each", () => {
  const prs = [
    pr({ number: 1, contexts: [check({ id: 1, runId: 10 }), check({ id: 2, runId: 11, conclusion: "SUCCESS", name: "other" })] }),
    pr({ number: 2, contexts: [check({ id: 3, runId: 10 }), check({ id: 4, runId: 12, app: "greptile-apps" }), check({ id: 5, runId: 13, conclusion: "CANCELLED", name: "x" })] }),
    pr({ number: 3, contexts: [check({ id: 6, runId: 14 })], labels: ["vouch:unvouched"] }),
    pr({ number: 4, contexts: [check({ id: 7, runId: 15 })] }),
  ];
  assert.deepEqual(shepherd.failedRuns(prs, ["15"]).map((run) => [run.runId, run.number]), [[10, 1]]);
});

test("JSON merges are tried on trusted same-repository branches with conflicts, once per head and main", () => {
  const conflicted = (overrides) => pr({ mergeable: "CONFLICTING", ...overrides });
  const prs = [
    conflicted({ number: 1 }),
    conflicted({ number: 2, crossRepo: true }),
    conflicted({ number: 3, labels: [] }),
    conflicted({ number: 4, labels: ["vouch:trusted", "hold"] }),
    pr({ number: 5 }),
    conflicted({ number: 6, head: "b".repeat(40) }),
  ];
  const tried = { 6: { key: `${"b".repeat(40)}:main1` } };
  assert.deepEqual(shepherd.jsonCandidates(prs, tried, "main1").map((candidate) => candidate.number), [1]);
  assert.deepEqual(shepherd.jsonCandidates(prs, tried, "main2").map((candidate) => candidate.number), [1, 6]);
});

test("PRs whose base already landed are retargeted, others stay", () => {
  const prs = [pr({ number: 1, base: "stack/a" }), pr({ number: 2, base: "stack/b" }), pr({ number: 3 })];
  assert.deepEqual(shepherd.retargets(prs, new Set(["stack/a"]), "main").map((item) => item.number), [1]);
});

test("the merged-base query passes branch names as variables", () => {
  const { query, variables } = shepherd.mergedBasesQuery(["a\"b", "c"]);
  assert.deepEqual(variables, { b0: "a\"b", b1: "c" });
  assert.ok(!query.includes("a\"b"));
  assert.match(query, /\$b0: String!, \$b1: String!/);
});

test("the team list skips comments and denounced lines", () => {
  assert.deepEqual([...shepherd.parseTeam("# team\nmantrakp04\n\nshivamhwp extra\n-gone\n")], ["mantrakp04", "shivamhwp"]);
});

function node({ number = 1, updatedAt = ago(45), mergeable = "MERGEABLE", base = "main", threads = [], labels = ["vouch:trusted"], author = "mantrakp04", autoMerge = true, contexts = [], hasNextPage = false } = {}) {
  return {
    number,
    title: `PR ${number}`,
    url: `https://example.test/${number}`,
    updatedAt,
    isDraft: false,
    isCrossRepository: false,
    headRefName: `branch-${number}`,
    headRefOid: String(number).repeat(40).slice(0, 40),
    baseRefName: base,
    mergeable,
    state: "OPEN",
    author: { login: author },
    autoMergeRequest: autoMerge ? { enabledAt: ago(60) } : null,
    labels: { nodes: labels.map((name) => ({ name })) },
    reviewThreads: { nodes: threads.map((isResolved) => ({ isResolved })) },
    commits: { nodes: [{ commit: { oid: String(number).repeat(40).slice(0, 40), statusCheckRollup: { contexts: { pageInfo: { hasNextPage, endCursor: null }, nodes: contexts } } } }] },
  };
}

const passing = [
  { __typename: "CheckRun", databaseId: 1, name: "conventions", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { app: { slug: "github-actions" }, workflowRun: { databaseId: 5, workflow: { name: "Conventions" } } } },
  { __typename: "CheckRun", databaseId: 2, name: "Greptile Review", status: "COMPLETED", conclusion: "SUCCESS", checkSuite: { app: { slug: "greptile-apps" }, workflowRun: null } },
];

function fakeGithub({ pages, merged = {}, state = null }) {
  const calls = [];
  const queue = [...pages];
  const rest = {
    repos: {
      getContent: async () => {
        if (!state) throw Object.assign(new Error("missing"), { status: 404 });
        return { data: { content: Buffer.from(JSON.stringify({ version: shepherd.BOARD_VERSION, state })).toString("base64") } };
      },
    },
    git: {
      createTree: async (params) => (calls.push({ kind: "tree", params }), { data: { sha: "tree1" } }),
      createCommit: async (params) => (calls.push({ kind: "commit", params }), { data: { sha: "commit1" } }),
      updateRef: async (params) => {
        calls.push({ kind: "updateRef", params });
        throw Object.assign(new Error("missing"), { status: 422 });
      },
      createRef: async (params) => (calls.push({ kind: "createRef", params }), { data: {} }),
    },
    pulls: { update: async (params) => (calls.push({ kind: "retarget", params }), { data: {} }) },
    issues: {
      getLabel: async () => ({ data: {} }),
      createLabel: async () => ({ data: {} }),
      listComments: async () => ({ data: [] }),
      createComment: async (params) => (calls.push({ kind: "comment", params }), { data: { id: 500 + calls.length } }),
      updateComment: async (params) => (calls.push({ kind: "editComment", params }), { data: {} }),
      deleteComment: async (params) => (calls.push({ kind: "deleteComment", params }), { data: {} }),
      addLabels: async (params) => (calls.push({ kind: "label", params }), { data: {} }),
      removeLabel: async (params) => (calls.push({ kind: "unlabel", params }), { data: {} }),
    },
  };
  return {
    calls,
    rest,
    paginate: async (method, params) => (await method(params)).data,
    graphql: async (query, variables) => {
      if (query.includes("headRefName: $b0")) {
        const repository = {};
        Object.keys(variables).filter((key) => /^b\d+$/.test(key)).forEach((key) => {
          repository[key] = { nodes: merged[variables[key]] ? [{ number: 1, baseRefName: "main" }] : [] };
        });
        return { repository };
      }
      const page = queue.shift();
      if (!page) throw new Error("unexpected query");
      return { repository: { autoMergeAllowed: true, defaultBranchRef: { name: "main", target: { oid: "mainsha" } }, pullRequests: { pageInfo: { hasNextPage: false, endCursor: null }, nodes: page } } };
    },
  };
}

const core = { info() {}, warning() {} };
const context = { repo: { owner: "o", repo: "r" } };

test("a run flags a quiet PR with open threads, retargets a landed base, and writes the board", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, threads: [false], contexts: passing }), node({ number: 2, base: "stack/a", contexts: passing }), node({ number: 3, contexts: passing })]], merged: { "stack/a": true } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  const kinds = github.calls.map((call) => call.kind);
  assert.ok(kinds.includes("retarget"));
  assert.equal(github.calls.find((call) => call.kind === "retarget").params.pull_number, 2);
  const flagged = github.calls.filter((call) => call.kind === "label").map((call) => call.params.issue_number);
  assert.deepEqual(flagged, [1]);
  assert.match(github.calls.find((call) => call.kind === "comment" && call.params.issue_number === 1).params.body, /1 unresolved review thread/);
  assert.deepEqual(kinds.slice(-4), ["tree", "commit", "updateRef", "createRef"]);
  const written = JSON.parse(github.calls.find((call) => call.kind === "tree").params.tree[0].content);
  assert.equal(written.prs.length, 3);
  assert.deepEqual(written.prs.find((entry) => entry.number === 1).stalled, ["1 unresolved review thread"]);
  assert.equal(written.prs.find((entry) => entry.number === 3).gate, "success");
  assert.ok(written.state.stalled["1"].commentId);
  assert.equal(board.prs.length, 3);
});

test("a run clears a PR that's no longer held and drops its note", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, labels: ["vouch:trusted", "stalled"], updatedAt: ago(2), contexts: passing })]], state: { stalled: { 1: { key: "old", commentId: 42 } } } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.deepEqual(github.calls.filter((call) => ["unlabel", "deleteComment"].includes(call.kind)).map((call) => call.kind), ["unlabel", "deleteComment"]);
  assert.equal(github.calls.find((call) => call.kind === "deleteComment").params.comment_id, 42);
  assert.deepEqual(board.state.stalled, {});
});

test("a dry run reads and plans but writes nothing", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, threads: [false], contexts: passing }), node({ number: 2, base: "stack/a" })]], merged: { "stack/a": true } });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(github.calls, []);
  assert.deepEqual(board.actions.map((action) => action.action).sort(), ["retarget", "stalled", "stalled"]);
});

test("conflicting trusted branches go to the JSON merge with the App token, and the result is noted", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING", contexts: passing }), node({ number: 2, mergeable: "CONFLICTING", contexts: passing })]] });
  const seen = [];
  const mergeCandidates = ({ candidates, token, defaultBranch }) => {
    seen.push({ numbers: candidates.map((candidate) => candidate.number), token, defaultBranch });
    return [
      { number: 1, head: candidates[0].head, outcome: "merged", files: ["crates/ardia-telemetry/port-fields.json"] },
      { number: 2, head: candidates[1].head, outcome: "refused", files: ["a.json"], detail: "$.x: both sides set different values" },
    ];
  };
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "app-token", mergeCandidates });
  assert.deepEqual(seen, [{ numbers: [1, 2], token: "app-token", defaultBranch: "main" }]);
  assert.match(github.calls.find((call) => call.kind === "comment" && call.params.issue_number === 1).params.body, /git pull --no-rebase/);
  assert.equal(board.state.jsonTried["2"].outcome, "refused");
  assert.match(board.prs.find((entry) => entry.number === 2).stalled.join("\n"), /the JSON merge stopped: \$\.x/);
});

test("without the App token no branch is touched", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, mergeable: "CONFLICTING", contexts: passing })]] });
  let called = false;
  await shepherd.run({ github, context, core, now: NOW, appToken: "", mergeCandidates: () => ((called = true), []) });
  assert.equal(called, false);
});

test("at most a handful of PRs are newly flagged in one run", async () => {
  const nodes = Array.from({ length: shepherd.MAX_NEW_FLAGS + 5 }, (_, index) => node({ number: index + 1, threads: [false], contexts: passing }));
  const github = fakeGithub({ pages: [nodes] });
  await shepherd.run({ github, context, core, now: NOW, appToken: "" });
  assert.equal(github.calls.filter((call) => call.kind === "label").length, shepherd.MAX_NEW_FLAGS);
});

test("PRs quiet for days end the read", async () => {
  const github = fakeGithub({ pages: [[node({ number: 1, contexts: passing }), node({ number: 2, updatedAt: ago(5 * 24 * 60) })]] });
  const board = await shepherd.run({ github, context, core, now: NOW, appToken: "", dryRun: true });
  assert.deepEqual(board.prs.map((entry) => entry.number), [1]);
});

test("an App JWT is signed RS256 with the App as issuer and a short life", () => {
  const { privateKey, publicKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
  const pem = privateKey.export({ type: "pkcs1", format: "pem" });
  const jwt = appToken.appJwt(12345, pem, 1000000);
  const [header, payload, signature] = jwt.split(".");
  const decode = (part) => JSON.parse(Buffer.from(part.replace(/-/g, "+").replace(/_/g, "/"), "base64").toString("utf8"));
  assert.deepEqual(decode(header), { alg: "RS256", typ: "JWT" });
  assert.deepEqual(decode(payload), { iat: 1000000 - 60, exp: 1000000 + 540, iss: "12345" });
  assert.ok(crypto.createVerify("RSA-SHA256").update(`${header}.${payload}`).verify(publicKey, Buffer.from(signature.replace(/-/g, "+").replace(/_/g, "/"), "base64")));
  assert.throws(() => appToken.appJwt("12; rm", pem));
});

test("an installation token is asked for this repository only, with the permissions given", async () => {
  const { privateKey } = crypto.generateKeyPairSync("rsa", { modulusLength: 2048 });
  const requests = [];
  const fetchImpl = async (url, init) => {
    requests.push({ url, method: init.method, body: init.body ? JSON.parse(init.body) : null });
    const body = url.endsWith("/installation") ? { id: 77 } : { token: "ghs_x", expires_at: "later" };
    return { ok: true, status: 200, text: async () => JSON.stringify(body) };
  };
  const issued = await appToken.installationToken({ appId: 1, privateKey: privateKey.export({ type: "pkcs1", format: "pem" }), owner: "o", repo: "r", permissions: appToken.parsePermissions("contents=write,workflows=write"), fetchImpl });
  assert.equal(issued.token, "ghs_x");
  assert.deepEqual(requests.map((request) => [request.method, request.url]), [["GET", "https://api.github.com/repos/o/r/installation"], ["POST", "https://api.github.com/app/installations/77/access_tokens"]]);
  assert.deepEqual(requests[1].body, { repositories: ["r"], permissions: { contents: "write", workflows: "write" } });
  assert.throws(() => appToken.parsePermissions("contents=admin"));
  assert.throws(() => appToken.parsePermissions("Contents=write"));
});

test("the shepherd runs only on a schedule or by hand, from the default branch, and masks its App token", () => {
  const text = fs.readFileSync(path.join(WORKFLOWS, "pr-shepherd.yml"), "utf8");
  const triggers = /^on:\n([\s\S]*?)\n\S/m.exec(text)[1];
  assert.deepEqual([...triggers.matchAll(/^ {2}([a-z_]+):/gm)].map(([, name]) => name), ["schedule", "workflow_dispatch"]);
  assert.match(text, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.match(text, /persist-credentials: false/);
  assert.match(text, /::add-mask::\$token/);
  assert.doesNotMatch(text, /pull_request|workflow_run|issue_comment/);
});
