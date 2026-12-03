const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const cla = require("./cla.cjs");

const REPO_ID = 1274703665;
const SIGN = "I have read the CLA Document and I hereby sign the CLA";
const NORMALIZED_SIGN = `  ${SIGN.toLowerCase().replace("hereby ", "hereby\n ")}  `;
const NOT_SIGNED_TAIL = "<sub>You can retrigger this bot by commenting **recheck** in this Pull Request. </sub><sub>Posted by the **CLA Assistant Lite bot**.</sub>";
const SIGNED_COMMENT = `${cla.CONFIG.allSignedComment}<br/><sub>Posted by the ****CLA Assistant Lite bot****.</sub>`;
const NOT_SIGNED_ONE = `${cla.CONFIG.notSignedComment}\n   - - -\n   ${SIGN}\n   - - -\n   ${NOT_SIGNED_TAIL}`;

const users = {
  owner: { login: "mantrakp04", databaseId: 87142457 },
  alice: { login: "alice", databaseId: 2002 },
  bob: { login: "bob", databaseId: 3003 },
  dependabot: { login: "dependabot[bot]", databaseId: 49699333 },
};

function commitBy(user, { name, email = "x@example.com", committer = user } = {}) {
  return {
    commit: {
      author: { email, name: name || (user ? user.login : "Someone"), user: user || null },
      committer: { name: "GitHub", user: committer || null },
    },
  };
}

function prAuthor(user) {
  return user.login.endsWith("[bot]")
    ? { __typename: "Bot", login: user.login.replace(/\[bot\]$/, ""), databaseId: user.databaseId }
    : { __typename: "User", login: user.login, databaseId: user.databaseId };
}

function commentBy(login, body, id, { bot = false, databaseId } = {}) {
  const author = bot
    ? { __typename: "Bot", login: login.replace(/\[bot\]$/, ""), databaseId: databaseId || 41898282 }
    : { __typename: "User", login, databaseId: databaseId || Object.values(users).find((user) => user.login === login).databaseId };
  return { fullDatabaseId: String(id), createdAt: "2026-11-23T10:00:00Z", body, author };
}

function currentPull(overrides = {}) {
  return { number: 77, state: "open", head: { sha: "head1", ref: "feature", repo: { full_name: "alice/ardia" } }, ...overrides };
}

function targetRun(id, conclusion, overrides = {}) {
  return {
    id, conclusion, status: "completed", head_sha: "head1", head_branch: "feature", head_repository: { full_name: "alice/ardia" },
    pull_requests: [{ number: 77, base: { repo: { id: REPO_ID } } }],
    ...overrides,
  };
}

function fakeGithub({
  commits = [], comments = [], signed = [], fileMissing = false, truncated = false, runs = [], conflictOnce = false, author, rerunError = null,
  commitPageHead = "head1", matchingPulls = [currentPull()], livePull = currentPull(), settledRun,
} = {}) {
  const firstAuthor = commits.length && commits[0].commit.author.user;
  const pullAuthor = prAuthor(author || firstAuthor || users.owner);
  const calls = [];
  const file = { signedContributors: signed };
  let sha = "blob1";
  let conflicted = false;
  const page = (list, after, size) => {
    const start = after ? Number(after) : 0;
    const nodes = list.slice(start, start + size);
    return { nodes, pageInfo: { hasNextPage: start + size < list.length, endCursor: String(start + size) } };
  };
  const record = (name, handler) => async (params) => {
    calls.push({ name, params });
    return handler(params || {});
  };
  const blob = () => (fileMissing ? null : { oid: sha, text: truncated ? "" : JSON.stringify(file), isTruncated: truncated });
  const graphql = async (query, variables) => {
    const operation = /query (\w+)/.exec(query)[1];
    calls.push({ name: `graphql.${operation}`, params: variables });
    if (operation === "ClaSignatures") return { repository: { signatures: blob() } };
    assert.doesNotMatch(query, /committer\s*\{/);
    if (operation === "ClaCommits") {
      assert.match(query, /headRefOid/);
      return { repository: { pullRequest: commitPageHead && { headRefOid: commitPageHead, commits: page(commits, variables.after, 100) } } };
    }
    if (operation === "ClaComments") return { repository: { pullRequest: { headRefOid: "head1", comments: page(comments, variables.after, 100) } } };
    assert.equal(variables.signatures, "cla-signatures:signatures/cla-v1.json");
    return {
      repository: {
        signatures: blob(),
        pullRequest: { author: pullAuthor, headRefOid: "head1", headRefName: "feature", headRepository: { nameWithOwner: "alice/ardia" }, commits: page(commits, null, 100), comments: page(comments, null, 100) },
      },
    };
  };
  const rest = {
    repos: {
      getContent: record("repos.getContent", () => ({ data: { content: Buffer.from(JSON.stringify(file)).toString("base64"), encoding: "base64" } })),
      createOrUpdateFileContents: record("repos.createOrUpdateFileContents", (params) => {
        if (conflictOnce && !conflicted) {
          conflicted = true;
          file.signedContributors.push({ name: "racer", id: 9999 });
          sha = "blob2";
          throw Object.assign(new Error("conflict"), { status: 409 });
        }
        return { data: {} };
      }),
    },
    issues: {
      createComment: record("issues.createComment", () => ({ data: {} })),
      updateComment: record("issues.updateComment", () => ({ data: {} })),
      lock: record("issues.lock", () => ({ data: {} })),
    },
    actions: {
      listWorkflowRuns: record("actions.listWorkflowRuns", () => ({ data: { workflow_runs: runs } })),
      getWorkflowRun: record("actions.getWorkflowRun", ({ run_id }) => ({ data: settledRun || runs.find((run) => run.id === run_id) })),
      reRunWorkflow: record("actions.reRunWorkflow", () => {
        if (rerunError) throw rerunError;
        return { data: {} };
      }),
    },
    pulls: {
      get: record("pulls.get", () => ({ data: livePull })),
      list: record("pulls.list", () => ({ data: matchingPulls })),
    },
  };
  return { graphql, rest, calls, names: () => calls.map((call) => call.name), named: (name) => calls.filter((call) => call.name === name) };
}

function fakeCore() {
  const core = { failed: null, errors: [] };
  core.info = () => {};
  core.warning = () => {};
  core.error = (message) => core.errors.push(message);
  core.setFailed = (message) => (core.failed = message);
  return core;
}

function pullEvent(action, extra = {}) {
  return {
    eventName: "pull_request_target",
    actor: "alice",
    repo: { owner: "ardia-browser", repo: "ardia" },
    payload: { action, repository: { id: REPO_ID }, pull_request: { number: 77, merged: false, head: { sha: "head1" }, ...extra } },
  };
}

function commentEvent(body, login = "alice", type = "User") {
  return {
    eventName: "issue_comment",
    actor: login,
    repo: { owner: "ardia-browser", repo: "ardia" },
    payload: { action: "created", repository: { id: REPO_ID }, issue: { number: 77, pull_request: {} }, comment: { body, user: { login, type } } },
  };
}

async function runWith(github, context, settle = async () => {}) {
  const core = fakeCore();
  const outcome = await cla.run({ github, context, core, settle });
  return { core, outcome };
}

test("the owner's push costs one GraphQL read and nothing else", async () => {
  const github = fakeGithub({ commits: [commitBy(users.owner), commitBy(users.owner), commitBy(users.dependabot)] });
  const { core } = await runWith(github, pullEvent("synchronize"));
  assert.equal(core.failed, null);
  assert.deepEqual(github.names(), ["graphql.ClaPull"]);
});

test("a contributor who signed before passes with one read, and the action's re-run lookups are gone", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)], signed: [{ name: "alice", id: 2002 }] });
  for (const action of ["opened", "synchronize", "reopened"]) {
    const { core } = await runWith(github, pullEvent(action));
    assert.equal(core.failed, null, action);
  }
  assert.deepEqual(github.names(), ["graphql.ClaPull", "graphql.ClaPull", "graphql.ClaPull"]);
  const stale = await runWith(github, pullEvent("synchronize", { head: { sha: "old-head" } }));
  assert.match(stale.core.failed, /old-head.*head1/);
  assert.deepEqual(github.names().slice(3), ["graphql.ClaPull"]);
});

test("an unsigned contributor gets the action's comment once and the check fails", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)] });
  const { core } = await runWith(github, pullEvent("opened"));
  assert.equal(core.failed, "Committers of Pull Request number 77 have to sign the CLA 📝");
  assert.deepEqual(github.names(), ["graphql.ClaPull", "issues.createComment"]);
  assert.equal(github.named("issues.createComment")[0].params.body, NOT_SIGNED_ONE);
  assert.equal(github.named("issues.createComment")[0].params.issue_number, 77);
});

test("a push to an unsigned pull request whose comment already says so writes nothing", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)], comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true })] });
  const { core } = await runWith(github, pullEvent("synchronize"));
  assert.ok(core.failed);
  assert.deepEqual(github.names(), ["graphql.ClaPull"]);
});

test("signing by comment records the signature, flips the comment and re-runs the failed check", async () => {
  const github = fakeGithub({
    commits: [commitBy(users.alice), commitBy(users.owner)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", NORMALIZED_SIGN, 6400000001)],
    signed: [{ name: "torztomasz", id: 93620601, comment_id: 1, created_at: "2026-10-24T11:19:19Z", repoId: REPO_ID, pullRequestNo: 72 }],
    runs: [targetRun(555, "failure", { pull_requests: [] })],
  });
  const { core } = await runWith(github, commentEvent(NORMALIZED_SIGN));
  assert.equal(core.failed, null);
  assert.deepEqual(github.names(), [
    "graphql.ClaPull",
    "issues.updateComment",
    "repos.createOrUpdateFileContents",
    "actions.listWorkflowRuns",
    "pulls.list",
    "pulls.get",
    "actions.reRunWorkflow",
  ]);
  assert.deepEqual(github.named("issues.updateComment")[0].params, { owner: "ardia-browser", repo: "ardia", comment_id: 501, body: SIGNED_COMMENT });
  const put = github.named("repos.createOrUpdateFileContents")[0].params;
  assert.equal(put.branch, "cla-signatures");
  assert.equal(put.path, "signatures/cla-v1.json");
  assert.equal(put.sha, "blob1");
  assert.equal(put.message, "alice signed the CLA in ardia-browser/ardia#77");
  const written = Buffer.from(put.content, "base64").toString("utf8");
  assert.equal(written, JSON.stringify(JSON.parse(written), null, 2));
  assert.deepEqual(JSON.parse(written).signedContributors.at(-1), {
    name: "alice",
    id: 2002,
    comment_id: 6400000001,
    created_at: "2026-11-23T10:00:00Z",
    repoId: REPO_ID,
    pullRequestNo: 77,
  });
  assert.deepEqual(github.named("pulls.list")[0].params, {
    owner: "ardia-browser", repo: "ardia", state: "all", head: "alice:feature", per_page: 100,
  });
  assert.equal(JSON.parse(written).signedContributors.length, 2);
  assert.deepEqual(github.named("actions.listWorkflowRuns")[0].params, {
    owner: "ardia-browser",
    repo: "ardia",
    workflow_id: "cla.yml",
    event: "pull_request_target",
    head_sha: "head1",
    branch: "feature",
    per_page: 20,
  });
  assert.equal(github.named("actions.reRunWorkflow")[0].params.run_id, 555);
});

test("a recheck on a signed pull request whose last run passed re-runs nothing", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)], signed: [{ name: "alice", id: 2002 }], runs: [targetRun(556, "success")] });
  const { core } = await runWith(github, commentEvent("recheck"));
  assert.equal(core.failed, null);
  assert.deepEqual(github.names(), ["graphql.ClaPull", "actions.listWorkflowRuns", "pulls.get"]);
});

test("a signature by someone who isn't a committer, or before the bot asked, signs nobody", async () => {
  const stranger = fakeGithub({
    commits: [commitBy(users.alice)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("bob", SIGN, 601)],
  });
  assert.ok((await runWith(stranger, commentEvent(SIGN, "bob"))).core.failed);
  assert.deepEqual(stranger.names(), ["graphql.ClaPull"]);
  const early = fakeGithub({ commits: [commitBy(users.alice)], comments: [commentBy("alice", SIGN, 602)] });
  assert.ok((await runWith(early, pullEvent("opened"))).core.failed);
  assert.deepEqual(early.names(), ["graphql.ClaPull", "issues.createComment"]);
});

test("a look-alike bot comment from a person is not the bot's comment", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)], comments: [commentBy("bob", "Posted by the **CLA Assistant Lite bot**.", 700), commentBy("alice", SIGN, 701)] });
  const { core } = await runWith(github, pullEvent("synchronize"));
  assert.ok(core.failed);
  assert.deepEqual(github.names(), ["graphql.ClaPull", "issues.createComment"]);
  assert.deepEqual(github.named("repos.createOrUpdateFileContents"), []);
});

test("a commit from no GitHub user can't be signed for, and the comment says so", async () => {
  const github = fakeGithub({ commits: [commitBy(null, { name: "Ghost Writer" })] });
  const { core } = await runWith(github, pullEvent("opened"));
  assert.ok(core.failed);
  const body = github.named("issues.createComment")[0].params.body;
  assert.match(body, /\*\*Ghost Writer\*\* seems not to be a GitHub user\. You need a GitHub account to be able to sign the CLA\./);
});

test("an unlinked commit that only claims an exempt name still has to sign, and a linked committer can't hide it", async () => {
  for (const name of ["mantrakp04", "dependabot[bot]"]) {
    const github = fakeGithub({ commits: [commitBy(null, { name })] });
    const { core } = await runWith(github, pullEvent("opened"));
    assert.ok(core.failed, name);
    assert.match(github.named("issues.createComment")[0].params.body, new RegExp(`\\*\\*${name.replace(/[[\]]/g, "\\$&")}\\*\\* seems not to be a GitHub user`));
  }
  const behindTheOwner = fakeGithub({ commits: [commitBy(users.owner), commitBy(null, { name: "mantrakp04" })] });
  assert.ok((await runWith(behindTheOwner, pullEvent("opened"))).core.failed);
  const committedByTheOwner = fakeGithub({ commits: [commitBy(null, { name: "Ghost Writer", committer: users.owner })] });
  assert.ok((await runWith(committedByTheOwner, pullEvent("opened"))).core.failed);
  assert.match(committedByTheOwner.named("issues.createComment")[0].params.body, /\*\*Ghost Writer\*\* seems not to be a GitHub user/);
  const linked = fakeGithub({ commits: [commitBy(users.owner)] });
  assert.equal((await runWith(linked, pullEvent("opened"))).core.failed, null);
});

test("the pull request's author signs even when every commit is attributed to someone exempt", async () => {
  const github = fakeGithub({ author: users.alice, commits: [commitBy(users.owner), commitBy(users.dependabot)] });
  const { core } = await runWith(github, pullEvent("opened"));
  assert.ok(core.failed);
  assert.equal(github.named("issues.createComment")[0].params.body, NOT_SIGNED_ONE);
  const signing = fakeGithub({
    author: users.alice,
    commits: [commitBy(users.owner)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", SIGN, 6400000003)],
  });
  assert.equal((await runWith(signing, commentEvent(SIGN))).core.failed, null);
  const written = JSON.parse(Buffer.from(signing.named("repos.createOrUpdateFileContents")[0].params.content, "base64").toString("utf8"));
  assert.deepEqual(written.signedContributors.map((entry) => entry.id), [2002]);
  const byTheBot = fakeGithub({ author: users.dependabot, commits: [commitBy(users.dependabot)] });
  assert.equal((await runWith(byTheBot, pullEvent("opened"))).core.failed, null);
});

test("only the sign phrase itself is consent, not a quote, a question or a phrase with more after it", async () => {
  const refusals = [
    `${SIGN}? No, I do not consent.`,
    `> ${SIGN}`,
    `${SIGN}\n\nJust kidding, I don't.`,
    `I don't agree that ${SIGN}`,
  ];
  for (const body of refusals) {
    const github = fakeGithub({ commits: [commitBy(users.alice)], comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", body, 950)] });
    const { core } = await runWith(github, pullEvent("synchronize"));
    assert.ok(core.failed, body);
    assert.deepEqual(github.named("repos.createOrUpdateFileContents"), [], body);
    const unrelated = fakeGithub();
    assert.equal((await runWith(unrelated, commentEvent(body))).outcome, null);
    assert.deepEqual(unrelated.names(), [], body);
  }
  const botEvent = commentEvent(SIGN);
  botEvent.payload.comment.user.type = "Bot";
  const bot = fakeGithub();
  assert.equal((await runWith(bot, botEvent)).outcome, null);
  assert.deepEqual(bot.names(), []);
});

test("a check that never started is reported, not re-run, and a denied re-run fails the recovery", async () => {
  const signedBy = (runs, extra = {}) =>
    fakeGithub({
      commits: [commitBy(users.alice)],
      comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", SIGN, 6400000004)],
      runs,
      ...extra,
    });
  const blocked = signedBy([targetRun(570, "startup_failure")]);
  const blockedRun = await runWith(blocked, commentEvent(SIGN));
  assert.deepEqual(blocked.named("actions.reRunWorkflow"), []);
  assert.equal(blocked.named("repos.createOrUpdateFileContents").length, 1);
  assert.match(blockedRun.core.failed, /run 570 .*never started \(startup_failure\).*administrator.*Actions execution policy/);
  assert.equal(blockedRun.outcome.recovered, null);
  const denied = signedBy([targetRun(571, "failure")], {
    rerunError: Object.assign(new Error("Resource not accessible by integration"), { status: 403 }),
  });
  const deniedRun = await runWith(denied, commentEvent(SIGN));
  assert.deepEqual(denied.named("actions.reRunWorkflow").map((call) => call.params.run_id), [571]);
  assert.match(deniedRun.core.failed, /re-run of CLA run 571 .*was refused \(403\): Resource not accessible by integration/);
  assert.equal(deniedRun.outcome.recovered, null);
  const cancelled = signedBy([targetRun(572, "cancelled")]);
  const cancelledRun = await runWith(cancelled, commentEvent(SIGN));
  assert.equal(cancelledRun.core.failed, null);
  assert.equal(cancelledRun.outcome.recovered, 572);
});

test("recovery matches the pull request and head even when another PR shares the same source", async () => {
  const github = fakeGithub({
    commits: [commitBy(users.alice)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", SIGN, 6400000002)],
    runs: [
      targetRun(559, "failure", { pull_requests: [{ number: 78, base: { repo: { id: REPO_ID } } }] }),
      targetRun(560, "failure", { head_branch: "other" }),
      targetRun(561, "failure"),
    ],
  });
  await runWith(github, commentEvent(SIGN));
  assert.deepEqual(github.named("actions.reRunWorkflow").map((call) => call.params.run_id), [561]);
});

test("an unassociated fork run is ambiguous when another pull request uses the source branch", async () => {
  const settings = {
    commits: [commitBy(users.alice)], signed: [{ name: "alice", id: 2002 }],
    runs: [targetRun(562, "failure", { pull_requests: [] })],
  };
  const github = fakeGithub({
    ...settings,
    matchingPulls: [currentPull(), currentPull({ number: 78, state: "closed" })],
  });
  const { core } = await runWith(github, commentEvent("recheck"));
  assert.match(core.failed, /run 562 .*multiple pull requests/);
  assert.deepEqual(github.named("actions.reRunWorkflow"), []);
  const oldHead = currentPull({ number: 78, state: "closed", head: { ...currentPull().head, sha: "older-head" } });
  const unique = fakeGithub({ ...settings, matchingPulls: [currentPull(), oldHead] });
  assert.equal((await runWith(unique, commentEvent("recheck"))).outcome.recovered, 562);
});

test("recovery waits for an active run and checks the current head before re-running it", async () => {
  const active = targetRun(563, null, { status: "in_progress" });
  const settings = { commits: [commitBy(users.alice)], signed: [{ name: "alice", id: 2002 }], runs: [active] };
  const finishes = fakeGithub({ ...settings, settledRun: targetRun(563, "failure") });
  let waits = 0;
  const settle = async () => { waits++; };
  assert.equal((await runWith(finishes, commentEvent("recheck"), settle)).outcome.recovered, 563);
  assert.equal(waits, 1);
  assert.equal(finishes.named("actions.getWorkflowRun").length, waits);
  const stillRunning = fakeGithub(settings);
  const pending = await runWith(stillRunning, commentEvent("recheck"), settle);
  assert.match(pending.core.failed, /run 563 .*still in_progress/);
  assert.equal(stillRunning.named("actions.getWorkflowRun").length, 3);
  assert.deepEqual(stillRunning.named("actions.reRunWorkflow"), []);
  const moved = fakeGithub({
    ...settings, settledRun: targetRun(563, "failure"),
    livePull: currentPull({ head: { ...currentPull().head, sha: "head2" } }),
  });
  assert.match((await runWith(moved, commentEvent("recheck"))).core.failed, /head1.*head2/);
  assert.deepEqual(moved.named("actions.reRunWorkflow"), []);
});

test("two committers get the table the action wrote", () => {
  const map = { signed: [{ name: "alice", id: 2002 }], notSigned: [{ name: "bob", id: 3003 }], unknown: [] };
  assert.equal(
    cla.commentContent(false, map),
    `${cla.CONFIG.notSignedComment}\n   - - -\n   ${SIGN}\n   - - -\n   **1** out of **2** committers have signed the CLA.<br/>:white_check_mark: (alice)[https://github.com/alice]<br/>:x: @bob<br/>${NOT_SIGNED_TAIL}`,
  );
});

test("committers are read past the first 100 commits, and comments past the first 100", async () => {
  const commits = [...Array.from({ length: 150 }, () => commitBy(users.owner)), commitBy(users.bob)];
  const comments = [...Array.from({ length: 120 }, (_, at) => commentBy("alice", "looks good", 800 + at))];
  const github = fakeGithub({ commits, comments });
  const { core } = await runWith(github, pullEvent("synchronize"));
  assert.ok(core.failed);
  assert.deepEqual(github.names(), ["graphql.ClaPull", "graphql.ClaCommits", "graphql.ClaComments", "issues.createComment"]);
  assert.match(github.named("issues.createComment")[0].params.body, /we ask that|sign it by posting/);
  for (const commitPageHead of ["head2", null]) {
    const changed = fakeGithub({ commits: commits.slice(0, -1), comments, commitPageHead });
    assert.match((await runWith(changed, pullEvent("synchronize"))).core.failed, /changed or disappeared while reading commits/);
    assert.deepEqual(changed.names(), ["graphql.ClaPull", "graphql.ClaCommits"]);
  }
});

test("a signature that loses a race to another is written again on top of it", async () => {
  const github = fakeGithub({
    commits: [commitBy(users.alice)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", SIGN, 901)],
    conflictOnce: true,
  });
  const { core } = await runWith(github, commentEvent(SIGN));
  assert.equal(core.failed, null);
  const puts = github.named("repos.createOrUpdateFileContents");
  assert.equal(puts.length, 2);
  assert.equal(puts[1].params.sha, "blob2");
  const names = JSON.parse(Buffer.from(puts[1].params.content, "base64").toString("utf8")).signedContributors.map((entry) => entry.name);
  assert.deepEqual(names, ["racer", "alice"]);
});

test("a signature file too big for GraphQL is read once over REST", async () => {
  const github = fakeGithub({ commits: [commitBy(users.alice)], signed: [{ name: "alice", id: 2002 }], truncated: true });
  const { core } = await runWith(github, pullEvent("synchronize"));
  assert.equal(core.failed, null);
  assert.deepEqual(github.names(), ["graphql.ClaPull", "repos.getContent"]);
});

test("a missing signature file is created with the first signature", async () => {
  const github = fakeGithub({
    commits: [commitBy(users.alice)],
    comments: [commentBy("github-actions[bot]", NOT_SIGNED_ONE, 501, { bot: true }), commentBy("alice", SIGN, 902)],
    fileMissing: true,
  });
  await runWith(github, commentEvent(SIGN));
  const put = github.named("repos.createOrUpdateFileContents")[0].params;
  assert.equal(put.sha, undefined);
  assert.equal(put.message, "Create the CLA signature file");
});

test("a merged pull request is locked; a closed one is left alone; neither reads anything", async () => {
  const merged = fakeGithub();
  await runWith(merged, pullEvent("closed", { merged: true }));
  assert.deepEqual(merged.names(), ["issues.lock"]);
  const closed = fakeGithub();
  await runWith(closed, pullEvent("closed"));
  assert.deepEqual(closed.names(), []);
});

test("the workflow runs the default branch's script with no pull request code and no credentials on disk", () => {
  const text = fs.readFileSync(path.join(__dirname, "..", "workflows", "cla.yml"), "utf8");
  assert.ok(!/contributor-assistant/.test(text));
  assert.match(text, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.match(text, /persist-credentials: false/);
  assert.match(text, /sparse-checkout: \.github\n/);
  assert.ok(!/head\.(sha|ref)|pull_request\.head/.test(text), "never checks out the pull request");
  assert.match(text, /require\(`\$\{process\.env\.GITHUB_WORKSPACE\}\/\.github\/cla\/cla\.cjs`\)/);
  assert.match(text, /^permissions: \{\}$/m);
  const jobs = text.split(/^  (?=\w[\w-]*:$)/m).slice(1);
  const writesActions = jobs.filter((job) => /actions: write/.test(job));
  assert.equal(writesActions.length, 1);
  assert.match(writesActions[0], /github\.event_name == 'issue_comment'/);
  assert.match(writesActions[0], /contains\(github\.event\.comment\.body, 'hereby'\)/);
  assert.match(writesActions[0], /contains\(github\.event\.comment\.body, 'recheck'\)/);
  assert.ok(!/pull_request_target/.test(writesActions[0]));
});
