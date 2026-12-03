const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("fs");
const path = require("path");
const engine = require("./engine.cjs");

const HEAD = "a".repeat(40);
const ROOT = path.join(__dirname, "..", "..");
const TEAM_MEMBER = engine.parseList(fs.readFileSync(path.join(ROOT, ".github/TEAM.td"), "utf8")).keys().next().value;
const VOUCHED = [...engine.parseList(fs.readFileSync(path.join(ROOT, ".github/VOUCHED.td"), "utf8")).entries()].find(
  ([login, entry]) => !entry.denounced && login !== TEAM_MEMBER,
)[0];

function fakeGithub({ permissions = {}, statuses = [], pulls = {}, runs = [], listedPulls = [], jobs = {} } = {}) {
  const calls = [];
  const record = (name, result) => async (params) => {
    calls.push({ name, params });
    return typeof result === "function" ? result(params) : result;
  };
  const rest = {
    repos: {
      getCollaboratorPermissionLevel: record("permission", ({ username }) => {
        if (!(username in permissions)) {
          const error = new Error("not found");
          error.status = 404;
          throw error;
        }
        return { data: { permission: permissions[username] } };
      }),
      listCommitStatusesForRef: "statuses",
      createCommitStatus: record("createCommitStatus", { data: {} }),
    },
    pulls: {
      get: record("pulls.get", ({ pull_number }) => ({ data: pulls[pull_number] })),
      list: record("pulls.list", { data: listedPulls }),
    },
    actions: {
      listWorkflowRuns: "runs",
      cancelWorkflowRun: record("cancel", { data: {} }),
      getWorkflowRun: record("getRun", { data: { status: "completed" } }),
      reRunWorkflow: record("rerun", { data: {} }),
      listJobsForWorkflowRun: record("jobs", ({ run_id }) => ({ data: { jobs: jobs[run_id] || [{ name: "gate", conclusion: "success" }] } })),
    },
    reactions: { createForIssueComment: record("react", { data: {} }) },
  };
  const lists = { statuses, runs };
  return {
    calls,
    named: (name) => calls.filter((c) => c.name === name),
    rest,
    paginate: async (method, params) => {
      calls.push({ name: `paginate:${method}`, params });
      return lists[method];
    },
  };
}

function core() {
  const outputs = {};
  return {
    outputs,
    setOutput: (k, v) => (outputs[k] = v),
    info: () => {},
    summary: { addRaw() { return this; }, write: async () => {} },
  };
}

function pr(number, login, extra = {}) {
  return { number, state: "open", user: { login }, base: { ref: "main" }, head: { sha: HEAD, ref: "feature", repo: { id: 99 } }, ...extra };
}

test("denounced in either list loses, before team, write access or vouching", () => {
  const vouched = engine.parseList("alice\n-bob spam\nbob\ncarol\n-carol\ngithub:dave\nother:eve\n");
  const team = engine.parseList("-mallory\nowner\n");
  const status = (login, permission = "none") => engine.engineStatus({ vouched, team, login, permission });
  assert.equal(status("alice"), "vouched");
  assert.equal(status("bob", "write"), "denounced");
  assert.equal(status("carol"), "denounced");
  assert.equal(status("dave"), "vouched");
  assert.equal(status("eve"), "unknown");
  assert.equal(status("mallory", "admin"), "denounced");
  assert.equal(status("owner"), "team");
  assert.equal(status("zed", "write"), "collaborator");
  assert.equal(status("zed", "triage"), "unknown");
  assert.equal(status("helper[bot]", "write"), "unknown");
  assert.equal(engine.engineAllowed({ status: "denounced", approvedHead: true }).run, false);
  assert.equal(engine.engineAllowed({ status: "unknown", approvedHead: true }).run, true);
  assert.equal(engine.engineAllowed({ status: "unknown", approvedHead: false }).run, false);
  for (const text of ["- alice", "-alice\tspam", "-@alice", "alice\n-alice", "-helper[bot]"]) {
    const login = text.includes("helper") ? "helper[bot]" : "alice";
    const denied = engine.engineStatus({ vouched: engine.parseList(text), team: new Map(), login, permission: "write" });
    assert.equal(denied, "denounced", text);
    assert.equal(engine.engineAllowed({ status: denied, approvedHead: true }).run, false, text);
  }
});

test("the gate builds for the team, vouched authors and write collaborators, and nobody else unapproved", async () => {
  for (const [login, permissions, expected] of [
    [TEAM_MEMBER, {}, "true"],
    [VOUCHED, {}, "true"],
    ["writer", { writer: "write" }, "true"],
    ["stranger", { stranger: "read" }, "false"],
  ]) {
    const github = fakeGithub({ permissions, pulls: { 5: pr(5, login) } });
    const c = core();
    await engine.engineGate({ github, core: c, context: { repo: { owner: "o", repo: "r" }, payload: { pull_request: pr(5, login) } } });
    assert.equal(c.outputs.run, expected, login);
  }
});

test("an /engine approval counts only from github-actions for a maintainer, on that exact head", async () => {
  const approval = (creator, approver) => ({ context: engine.APPROVAL_CONTEXT, state: "success", creator: { login: creator }, description: `approved by @${approver}` });
  for (const [statuses, expected] of [
    [[approval("github-actions[bot]", "maint")], "true"],
    [[approval("someone", "maint")], "false"],
    [[approval("github-actions[bot]", "stranger")], "false"],
    [[], "false"],
  ]) {
    const github = fakeGithub({ permissions: { maint: "write", stranger: "read" }, statuses, pulls: { 5: pr(5, "stranger") } });
    const c = core();
    await engine.engineGate({ github, core: c, context: { repo: { owner: "o", repo: "r" }, payload: { pull_request: pr(5, "stranger") } } });
    assert.equal(c.outputs.run, expected);
  }
  const moved = fakeGithub({ permissions: { maint: "write" }, statuses: [approval("github-actions[bot]", "maint")], pulls: { 5: pr(5, "stranger", { head: { sha: "b".repeat(40), ref: "feature", repo: { id: 99 } } }) } });
  const c = core();
  await engine.engineGate({ github: moved, core: c, context: { repo: { owner: "o", repo: "r" }, payload: { pull_request: pr(5, "stranger") } } });
  assert.equal(c.outputs.run, "false");
});

test("/engine needs write access, approves the PR's current head and re-runs that PR's own run", async () => {
  const context = (login) => ({ repo: { owner: "o", repo: "r" }, payload: { comment: { id: 1, user: { login } }, issue: { number: 5 } } });
  const denied = fakeGithub({ permissions: { reader: "read" }, pulls: { 5: pr(5, "stranger") } });
  await engine.engineCommand({ github: denied, core: core(), context: context("reader") });
  assert.equal(denied.named("createCommitStatus").length, 0);
  assert.equal(denied.named("react")[0].params.content, "-1");

  const runs = [
    { id: 10, status: "completed", head_branch: "other", head_repository: { id: 99 } },
    { id: 11, status: "completed", head_branch: "feature", head_repository: { id: 98 } },
    { id: 12, status: "completed", head_branch: "feature", head_repository: { id: 99 } },
  ];
  const github = fakeGithub({ permissions: { maint: "write" }, pulls: { 5: pr(5, "stranger") }, runs });
  await engine.engineCommand({ github, core: core(), context: context("maint") });
  const status = github.named("createCommitStatus")[0].params;
  assert.equal(status.sha, HEAD);
  assert.equal(status.context, engine.APPROVAL_CONTEXT);
  assert.equal(status.description, "approved by @maint");
  assert.deepEqual(github.named("rerun").map((c) => c.params.run_id), [12]);
});

test("/engine re-runs the newest run whose gate ran, not a later title or body edit that skipped it", async () => {
  const context = { repo: { owner: "o", repo: "r" }, payload: { comment: { id: 1, user: { login: "maint" } }, issue: { number: 5 } } };
  const runs = [
    { id: 30, status: "completed", head_branch: "feature", head_repository: { id: 99 } },
    { id: 31, status: "completed", head_branch: "feature", head_repository: { id: 99 } },
    { id: 32, status: "completed", head_branch: "feature", head_repository: { id: 99 } },
  ];
  const skipped = [{ name: "checks", conclusion: "skipped" }, { name: "gate", conclusion: "skipped" }];
  const edited = fakeGithub({ permissions: { maint: "write" }, pulls: { 5: pr(5, "stranger") }, runs, jobs: { 32: skipped, 31: skipped } });
  await engine.engineCommand({ github: edited, core: core(), context });
  assert.deepEqual(edited.named("rerun").map((c) => c.params.run_id), [30]);
  assert.equal(edited.named("react")[0].params.content, "rocket");

  const none = fakeGithub({ permissions: { maint: "write" }, pulls: { 5: pr(5, "stranger") }, runs, jobs: { 30: skipped, 31: skipped, 32: skipped } });
  await engine.engineCommand({ github: none, core: core(), context });
  assert.equal(none.named("rerun").length, 0);
  assert.equal(none.named("react")[0].params.content, "confused");
});

test("the store finds the pull request by head repository and sha, and re-decides", async () => {
  const run = { id: 77, run_attempt: 2, event: "pull_request", head_sha: HEAD, head_branch: "feature", head_repository: { id: 99, owner: { login: "fork" } } };
  const ok = fakeGithub({ listedPulls: [pr(5, VOUCHED)], pulls: { 5: pr(5, VOUCHED) } });
  const c = core();
  await engine.engineStoreTarget({ github: ok, core: c, context: { repo: { owner: "o", repo: "r" }, payload: { workflow_run: run } } });
  assert.deepEqual(c.outputs, { store: "true", pr: "5", attempt: "77-2" });

  const otherRepo = fakeGithub({ listedPulls: [pr(5, VOUCHED, { head: { sha: HEAD, ref: "feature", repo: { id: 1 } } })] });
  const c2 = core();
  await engine.engineStoreTarget({ github: otherRepo, core: c2, context: { repo: { owner: "o", repo: "r" }, payload: { workflow_run: run } } });
  assert.equal(c2.outputs.store, "false");

  const stranger = fakeGithub({ listedPulls: [pr(5, "stranger")], pulls: { 5: pr(5, "stranger") }, permissions: { stranger: "read" } });
  const c3 = core();
  await engine.engineStoreTarget({ github: stranger, core: c3, context: { repo: { owner: "o", repo: "r" }, payload: { workflow_run: run } } });
  assert.equal(c3.outputs.store, "false");
});

test("access: vouched, team and maintainers read; denounced, members and bots are never outside collaborators", () => {
  const plan = engine.engineAccessPlan({
    vouched: engine.parseList("alice\nbob\n-carol\ndave\n"),
    team: engine.parseList("owner\n-mallory\n"),
    maintainers: ["Writer", "owner", "carol", "ci[bot]"],
    members: ["owner"],
    outside: ["Alice", "carol", "gone", "mallory"],
    pending: ["dave", "eve"],
  });
  assert.deepEqual(plan.add, ["bob", "writer"]);
  assert.deepEqual(plan.remove, ["carol", "gone", "mallory"]);
  assert.deepEqual(plan.cancel, ["eve"]);
  assert.ok(!plan.keep.includes("carol") && !plan.keep.includes("mallory") && !plan.keep.includes("owner"));
});

test("only pull requests into the default branch build, store or take /engine", async () => {
  const intoRelease = pr(5, TEAM_MEMBER, { base: { ref: "release/1" } });
  const gate = fakeGithub({ pulls: { 5: intoRelease } });
  const c = core();
  await engine.engineGate({ github: gate, core: c, context: { repo: { owner: "o", repo: "r" }, payload: { pull_request: intoRelease } } });
  assert.equal(c.outputs.run, "false");

  const run = { id: 77, run_attempt: 1, event: "pull_request", head_sha: HEAD, head_branch: "feature", head_repository: { id: 99, owner: { login: "fork" } } };
  const twins = fakeGithub({ listedPulls: [pr(5, VOUCHED), pr(6, VOUCHED, { base: { ref: "release/1" } })], pulls: { 5: pr(5, VOUCHED) } });
  const c2 = core();
  await engine.engineStoreTarget({ github: twins, core: c2, context: { repo: { owner: "o", repo: "r" }, payload: { workflow_run: run } } });
  assert.equal(c2.outputs.pr, "5");

  const runs = [
    { id: 20, status: "completed", head_branch: "feature", head_repository: { id: 99 }, pull_requests: [{ number: 6 }] },
    { id: 19, status: "completed", head_branch: "feature", head_repository: { id: 99 }, pull_requests: [{ number: 5 }] },
  ];
  const command = fakeGithub({ permissions: { maint: "write" }, pulls: { 5: pr(5, "stranger") }, runs });
  await engine.engineCommand({ github: command, core: core(), context: { repo: { owner: "o", repo: "r" }, payload: { comment: { id: 1, user: { login: "maint" } }, issue: { number: 5 } } } });
  assert.deepEqual(command.named("rerun").map((c) => c.params.run_id), [19]);
});

test("access cuts write grants to read, keeps current grants when maintainers can't be listed, and counts pending seats", () => {
  const vouched = engine.parseList("alice\n-carol\n");
  const team = engine.parseList("owner\n");
  const plan = engine.engineAccessPlan({ vouched, team, maintainers: [], members: ["owner"], outside: ["alice", "bob"], pending: [], roles: { alice: "write", bob: "read" } });
  assert.deepEqual(plan.downgrade, ["alice"]);
  assert.deepEqual(plan.remove, ["bob"]);

  const fallback = engine.engineAccessPlan({ vouched, team, maintainers: null, members: [], outside: ["carol", "writer"], pending: ["helper"] });
  assert.deepEqual(fallback.remove, ["carol"]);
  assert.deepEqual(fallback.cancel, []);
  assert.ok(fallback.keep.includes("writer") && fallback.keep.includes("helper"));

  const capped = engine.engineAccessPlan({ vouched: engine.parseList("a\nb\nc\n-d\n"), team: new Map(), maintainers: [], members: [], outside: ["d"], pending: ["a"] });
  const budget = engine.seatBudget({ outside: ["d"], pending: ["a"], plan: capped, limit: 2 });
  assert.deepEqual(capped.remove, ["d"]);
  assert.equal(budget.held, 1);
  assert.deepEqual(budget.invite, ["b"]);
  assert.deepEqual(budget.skipped, ["c"]);
  assert.deepEqual(engine.seatBudget({ outside: [], pending: [], plan: { add: ["x"], remove: [], cancel: [] }, limit: 0 }).invite, ["x"]);
});

function fakeEngines({ outside = [], invitations = [], members = [], failRemove = [] }) {
  const calls = [];
  const lists = { members, outside, invitations };
  const api = (name, fn) => async (params) => {
    calls.push({ name, params });
    return fn ? fn(params) : { data: {} };
  };
  return {
    calls,
    named: (name) => calls.filter((c) => c.name === name),
    rest: {
      orgs: { listMembers: "members" },
      repos: {
        listCollaborators: "outside",
        listInvitations: "invitations",
        removeCollaborator: api("remove", ({ username }) => {
          if (failRemove.includes(username)) {
            const error = new Error("forbidden");
            error.status = 403;
            throw error;
          }
          return { data: {} };
        }),
        deleteInvitation: api("withdraw"),
        updateInvitation: api("updateInvitation"),
        addCollaborator: api("add"),
      },
    },
    paginate: async (method) => lists[method],
  };
}

async function sync({ engines, ardiaCollaborators = [], limit = "0" }) {
  process.env.ENGINES_REPO = "ardia-browser/engines";
  process.env.ENGINES_TOKEN = "t";
  process.env.DRY_RUN = "false";
  process.env.MAX_OUTSIDE_COLLABORATORS = limit;
  const github = { paginate: async () => ardiaCollaborators, rest: { repos: { listCollaborators: "c" } } };
  const c = core();
  c.warning = () => {};
  try {
    return await engine.engineAccessSync({ github, context: { repo: { owner: "ardia-browser", repo: "ardia" }, payload: {} }, core: c, getOctokit: () => engines });
  } catch (error) {
    return { error };
  }
}

test("a failed removal leaves no room for a new invitation under the seat cap", async () => {
  const engines = fakeEngines({ outside: [{ login: "stale", role_name: "read" }], failRemove: ["stale"] });
  const result = await sync({ engines, limit: "1" });
  assert.ok(result.error && /remove stale: 403/.test(result.error.message));
  assert.equal(engines.named("add").length, 0);
});

test("an elevated invitation is cut to read, and its accepted grant too", async () => {
  const engines = fakeEngines({
    invitations: [{ id: 7, invitee: { login: VOUCHED }, permissions: "admin" }],
    outside: [],
  });
  await sync({ engines });
  assert.deepEqual(engines.named("updateInvitation").map((c) => c.params), [
    { owner: "ardia-browser", repo: "engines", invitation_id: 7, permissions: "read" },
  ]);
  assert.equal(engines.named("add").filter((c) => c.params.username === VOUCHED).length, 0);
});

test("removals run first, write grants are cut to read, and every eligible person is invited as a reader", async () => {
  const engines = fakeEngines({ outside: [{ login: "gone", role_name: "read" }, { login: VOUCHED, role_name: "write" }] });
  const result = await sync({ engines });
  assert.equal(result.error, undefined);
  assert.equal(engines.calls.findIndex((c) => c.name === "remove") < engines.calls.findIndex((c) => c.name === "add"), true);
  const adds = engines.named("add").map((c) => c.params);
  assert.ok(adds.some((p) => p.username === VOUCHED && p.permission === "pull"));
  assert.ok(adds.every((p) => p.permission === "pull"));
});
