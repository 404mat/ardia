const crypto = require("node:crypto");
const fs = require("node:fs");
const os = require("node:os");
const path = require("node:path");
const gate = require("./gate.cjs");

const STALLED = "stalled";
const STALLED_SPEC = { name: STALLED, color: "fbca04", description: "Quiet for a while and not landing; the PR shepherd's note says why" };
const STALLED_MARKER = "<!-- ardia-land:stalled";
const MERGED_MARKER = "<!-- ardia-land:json-merged -->";
const RETARGET_MARKER = "<!-- ardia-land:retargeted -->";
const QUIET_MS = 30 * 60 * 1000;
const RECENT_MS = 3 * 24 * 60 * 60 * 1000;
const DAY_MS = 24 * 60 * 60 * 1000;
const MAX_FLAKY_DAYS = 14;
const MAX_JSON_MERGES = 5;
const MAX_FLAKE_RUNS = 10;
const EXAMINED_KEEP = 500;
const BOARD_BRANCH = "pr-board";
const BOARD_FILE = "board.json";
const BOARD_VERSION = 1;
const PAGE = 20;
const TRUSTED = "vouch:trusted";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const RUN_CI = "run-ci";
const FLAKY_PATH = path.join(__dirname, "flaky.json");
const TEAM_PATH = path.join(__dirname, "..", "TEAM.td");
const MAX_NEW_FLAGS = 15;

const BOARD_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    autoMergeAllowed
    defaultBranchRef { name target { oid } }
    pullRequests(states: OPEN, first: ${PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes {
        number title url updatedAt isDraft isCrossRepository headRefName headRefOid baseRefName mergeable state
        author { login }
        autoMergeRequest { enabledAt }
        labels(first: 50) { nodes { name } }
        reviewThreads(first: 100) { nodes { isResolved } }
        commits(last: 1) { nodes { commit { oid statusCheckRollup { contexts(first: ${gate.CONTEXT_PAGE}) { ${gate.CONTEXT_FIELDS} } } } } }
      }
    }
  }
}`;

function describe(node, contexts, complete) {
  return {
    number: node.number,
    title: node.title,
    url: node.url,
    updatedAt: node.updatedAt,
    state: node.state || "OPEN",
    isDraft: node.isDraft,
    crossRepo: Boolean(node.isCrossRepository),
    branch: node.headRefName,
    head: node.headRefOid,
    base: node.baseRefName,
    mergeable: node.mergeable,
    author: (node.author && node.author.login) || "",
    autoMerge: Boolean(node.autoMergeRequest),
    labels: node.labels.nodes.map((label) => label.name),
    threads: node.reviewThreads.nodes.filter((thread) => !thread.isResolved).length,
    contexts,
    complete,
  };
}

function nodeContexts(node) {
  const commit = node.commits.nodes[0] && node.commits.nodes[0].commit;
  const connection = commit && commit.statusCheckRollup && commit.statusCheckRollup.contexts;
  if (!commit || !connection) return { contexts: [], complete: Boolean(!commit || commit.oid === node.headRefOid) };
  if (commit.oid !== node.headRefOid || connection.pageInfo.hasNextPage) return null;
  return { contexts: connection.nodes.map(gate.normalizeContext).filter(Boolean), complete: true };
}

function untracked(pr) {
  const labels = new Set(pr.labels);
  return pr.isDraft || labels.has(gate.HOLD) || labels.has(DENOUNCED) || (labels.has(UNVOUCHED) && !labels.has(RUN_CI));
}

function stalledReasons(pr, verdict, defaultBranch, jsonAttempt, { team = null, autoMergeAllowed = true } = {}) {
  if (untracked(pr) || (team && !team.has(pr.author))) return null;
  const reasons = [];
  if (pr.base !== defaultBranch) reasons.push(`Based on \`${pr.base}\`, not \`${defaultBranch}\`: land or retarget its base first`);
  if (pr.mergeable === "CONFLICTING") {
    const handMerge = jsonAttempt && jsonAttempt.outcome === "refused" ? ` (the JSON merge stopped: ${jsonAttempt.detail})` : "";
    reasons.push(`Conflicts with \`${pr.base}\`: merge it and push${handMerge}`);
  }
  if (pr.threads) reasons.push(`${pr.threads} unresolved review thread${pr.threads === 1 ? "" : "s"}`);
  if (verdict.state === "failure") reasons.push(...verdict.reasons);
  if (verdict.state === "pending") reasons.push(...verdict.reasons.map((reason) => `Still waiting: ${reason}`));
  if (verdict.state === "success" && autoMergeAllowed && !pr.autoMerge && !reasons.length) reasons.push(`Green, but auto-merge is off: run \`scripts/agent/land ${pr.number}\``);
  return reasons;
}

function reasonsKey(reasons) {
  return crypto.createHash("sha256").update(reasons.join("\n")).digest("hex").slice(0, 12);
}

function stalledBody(pr, reasons, key, now) {
  const quiet = Math.round((now - Date.parse(pr.updatedAt)) / 60000);
  return [
    `${STALLED_MARKER} key=${key} -->`,
    `**Stalled:** quiet for ${quiet} min and not landing:`,
    "",
    ...reasons.map((reason) => `- ${reason}`),
    "",
    `This note updates itself and goes away once nothing holds the PR. \`scripts/agent/land --watch ${pr.number}\` waits on it.`,
  ].join("\n");
}

function stalledPlan(pr, reasons, previous, now) {
  const labeled = pr.labels.includes(STALLED);
  if (!reasons || !reasons.length) return labeled || previous ? { action: "clear" } : { action: "none" };
  const key = reasonsKey(reasons);
  if (labeled && previous && previous.key === key) return { action: "none" };
  if (now - Date.parse(pr.updatedAt) < QUIET_MS) return { action: "none" };
  return { action: "flag", key, body: stalledBody(pr, reasons, key, now) };
}

function validateFlaky(entries, now = Date.now()) {
  if (!Array.isArray(entries)) throw new Error("flaky.json must hold a list");
  const active = [];
  const expired = [];
  entries.forEach((entry, index) => {
    const where = `flaky.json entry ${index + 1}`;
    if (!entry || typeof entry !== "object") throw new Error(`${where} isn't an object`);
    if (!Number.isInteger(entry.issue) || entry.issue <= 0) throw new Error(`${where} needs the open issue that tracks the flake`);
    if (typeof entry.workflow !== "string" || !entry.workflow) throw new Error(`${where} needs its workflow name`);
    if (entry.job !== undefined && (typeof entry.job !== "string" || !entry.job)) throw new Error(`${where} has an empty job name`);
    if (typeof entry.pattern !== "string" || entry.pattern.length < 8) throw new Error(`${where} needs a pattern of at least 8 characters`);
    new RegExp(entry.pattern);
    const added = Date.parse(entry.added);
    const expires = Date.parse(entry.expires);
    if (!Number.isFinite(added) || !Number.isFinite(expires)) throw new Error(`${where} needs added and expires dates`);
    if (expires - added > MAX_FLAKY_DAYS * DAY_MS || expires < added) throw new Error(`${where} expires more than ${MAX_FLAKY_DAYS} days after it was added`);
    (expires + DAY_MS > now ? active : expired).push(entry);
  });
  return { active, expired };
}

function parseTeam(text) {
  return new Set(text.split("\n").map((line) => line.trim()).filter((line) => line && !line.startsWith("#") && !line.startsWith("-")).map((line) => line.split(/\s+/)[0]));
}

function loadTeam() {
  return parseTeam(fs.readFileSync(TEAM_PATH, "utf8"));
}

function loadFlaky(now) {
  return validateFlaky(JSON.parse(fs.readFileSync(FLAKY_PATH, "utf8")), now);
}

function matchFlake(entries, workflow, job, log) {
  return entries.find((entry) => entry.workflow === workflow && (!entry.job || entry.job === job) && new RegExp(entry.pattern, "m").test(log)) || null;
}

function failedRuns(prs, examined) {
  const runs = new Map();
  for (const pr of prs) {
    if (untracked(pr)) continue;
    for (const context of gate.latestContexts(pr.contexts)) {
      if (context.kind !== "check" || context.app !== "github-actions" || !context.runId) continue;
      if (context.status !== "COMPLETED" || !["FAILURE", "TIMED_OUT"].includes(context.conclusion)) continue;
      if (examined.includes(String(context.runId)) || runs.has(context.runId)) continue;
      runs.set(context.runId, { runId: context.runId, workflow: context.workflow, number: pr.number });
    }
  }
  return [...runs.values()].slice(0, MAX_FLAKE_RUNS);
}

function jsonCandidates(prs, tried, mainSha) {
  const candidates = [];
  for (const pr of prs) {
    if (pr.mergeable !== "CONFLICTING" || pr.crossRepo || untracked(pr) || !pr.labels.includes(TRUSTED)) continue;
    const attempt = tried[pr.number];
    if (attempt && attempt.key === `${pr.head}:${mainSha}`) continue;
    candidates.push({ number: pr.number, branch: pr.branch, head: pr.head });
  }
  return candidates.slice(0, MAX_JSON_MERGES);
}

function retargets(prs, mergedBases, defaultBranch) {
  return prs.filter((pr) => pr.base !== defaultBranch && mergedBases.has(pr.base));
}

function mergedBasesQuery(bases) {
  const variables = {};
  const fields = bases.map((base, index) => {
    variables[`b${index}`] = base;
    return `b${index}: pullRequests(headRefName: $b${index}, states: MERGED, first: 1, orderBy: { field: UPDATED_AT, direction: DESC }) { nodes { number baseRefName } }`;
  });
  const declared = bases.map((_, index) => `$b${index}: String!`).join(", ");
  return { query: `query($owner: String!, $name: String!${declared ? `, ${declared}` : ""}) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`, variables };
}

function boardEntry(pr, verdict, reasons, previous) {
  return {
    number: pr.number,
    title: pr.title,
    url: pr.url,
    author: pr.author,
    branch: pr.branch,
    head: pr.head,
    base: pr.base,
    draft: pr.isDraft,
    updatedAt: pr.updatedAt,
    gate: verdict.state,
    gateReasons: verdict.reasons,
    threads: pr.threads,
    mergeable: pr.mergeable,
    autoMerge: pr.autoMerge,
    labels: pr.labels,
    stalled: pr.labels.includes(STALLED) || Boolean(previous) ? reasons || [] : [],
  };
}

async function readState(github, repo) {
  try {
    const { data } = await github.rest.repos.getContent({ owner: repo.owner, repo: repo.repo, path: BOARD_FILE, ref: BOARD_BRANCH });
    const board = JSON.parse(Buffer.from(data.content, "base64").toString("utf8"));
    return board.version === BOARD_VERSION && board.state ? board.state : {};
  } catch (error) {
    if (error.status === 404) return {};
    throw error;
  }
}

async function writeBoard(github, repo, board) {
  const content = `${JSON.stringify(board, null, 1)}\n`;
  const { data: tree } = await github.rest.git.createTree({ owner: repo.owner, repo: repo.repo, tree: [{ path: BOARD_FILE, mode: "100644", type: "blob", content }] });
  const { data: commit } = await github.rest.git.createCommit({ owner: repo.owner, repo: repo.repo, message: `PR board ${board.generatedAt}`, tree: tree.sha, parents: [] });
  try {
    await github.rest.git.updateRef({ owner: repo.owner, repo: repo.repo, ref: `heads/${BOARD_BRANCH}`, sha: commit.sha, force: true });
  } catch (error) {
    if (error.status !== 422 && error.status !== 404) throw error;
    await github.rest.git.createRef({ owner: repo.owner, repo: repo.repo, ref: `refs/heads/${BOARD_BRANCH}`, sha: commit.sha });
  }
}

async function readPrs(github, repo, now) {
  const prs = [];
  let cursor = null;
  let defaultBranch = "main";
  let mainSha = "";
  let autoMergeAllowed = false;
  for (let page = 0; page < 50; page += 1) {
    const data = await github.graphql(BOARD_QUERY, { owner: repo.owner, name: repo.repo, cursor });
    defaultBranch = data.repository.defaultBranchRef.name;
    mainSha = data.repository.defaultBranchRef.target.oid;
    autoMergeAllowed = Boolean(data.repository.autoMergeAllowed);
    const connection = data.repository.pullRequests;
    let older = false;
    for (const node of connection.nodes) {
      if (now - Date.parse(node.updatedAt) > RECENT_MS) {
        older = true;
        break;
      }
      let read = nodeContexts(node);
      if (!read) {
        const full = await gate.readPull(github, repo, node.number);
        read = full ? { contexts: full.contexts, complete: full.complete } : { contexts: [], complete: false };
      }
      prs.push(describe(node, read.contexts, read.complete));
    }
    if (older || !connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  return { prs, defaultBranch, mainSha, autoMergeAllowed };
}

async function findStalledComment(github, repo, number) {
  const comments = await github.paginate(github.rest.issues.listComments, { owner: repo.owner, repo: repo.repo, issue_number: number, per_page: 100 });
  const found = comments.filter((comment) => comment.user && comment.user.login === "github-actions[bot]" && (comment.body || "").startsWith(STALLED_MARKER));
  return found.length ? found[found.length - 1].id : null;
}

async function applyStalled(github, repo, pr, plan, previous, core) {
  const params = { owner: repo.owner, repo: repo.repo, issue_number: pr.number };
  if (plan.action === "clear") {
    if (pr.labels.includes(STALLED)) {
      await github.rest.issues.removeLabel({ ...params, name: STALLED }).catch((error) => {
        if (error.status !== 404) throw error;
      });
    }
    const commentId = (previous && previous.commentId) || (await findStalledComment(github, repo, pr.number));
    if (commentId) {
      await github.rest.issues.deleteComment({ owner: repo.owner, repo: repo.repo, comment_id: commentId }).catch((error) => {
        if (error.status !== 404) throw error;
      });
    }
    core.info(`#${pr.number}: no longer stalled`);
    return null;
  }
  let commentId = (previous && previous.commentId) || (await findStalledComment(github, repo, pr.number));
  if (commentId) {
    try {
      await github.rest.issues.updateComment({ owner: repo.owner, repo: repo.repo, comment_id: commentId, body: plan.body });
    } catch (error) {
      if (error.status !== 404) throw error;
      commentId = null;
    }
  }
  if (!commentId) commentId = (await github.rest.issues.createComment({ ...params, body: plan.body })).data.id;
  if (!pr.labels.includes(STALLED)) await github.rest.issues.addLabels({ ...params, labels: [STALLED] });
  core.info(`#${pr.number}: stalled (${plan.key})`);
  return { key: plan.key, commentId };
}

async function rerunFlakes(github, repo, runs, entries, examined, core) {
  const rerun = [];
  for (const candidate of runs) {
    examined.push(String(candidate.runId));
    const { data: runInfo } = await github.rest.actions.getWorkflowRun({ owner: repo.owner, repo: repo.repo, run_id: candidate.runId });
    if (runInfo.run_attempt > 1 || runInfo.status !== "completed") continue;
    const jobs = await github.paginate(github.rest.actions.listJobsForWorkflowRun, { owner: repo.owner, repo: repo.repo, run_id: candidate.runId, filter: "latest", per_page: 100 });
    const failed = jobs.filter((job) => job.conclusion === "failure" || job.conclusion === "timed_out");
    if (!failed.length) continue;
    let matched = null;
    for (const job of failed) {
      const { data: log } = await github.rest.actions.downloadJobLogsForWorkflowRun({ owner: repo.owner, repo: repo.repo, job_id: job.id });
      const entry = matchFlake(entries, runInfo.name, job.name, String(log));
      if (!entry) {
        matched = null;
        break;
      }
      matched = matched || entry;
    }
    if (!matched) continue;
    await github.rest.actions.reRunWorkflowFailedJobs({ owner: repo.owner, repo: repo.repo, run_id: candidate.runId });
    rerun.push({ runId: candidate.runId, number: candidate.number, issue: matched.issue });
    core.info(`#${candidate.number}: re-ran ${runInfo.name} run ${candidate.runId}, a known flake (#${matched.issue})`);
  }
  return rerun;
}

async function ensureLabel(github, repo, spec) {
  try {
    await github.rest.issues.getLabel({ owner: repo.owner, repo: repo.repo, name: spec.name });
  } catch (error) {
    if (error.status !== 404) throw error;
    await github.rest.issues.createLabel({ owner: repo.owner, repo: repo.repo, ...spec });
  }
}

async function run({ github, context, core, now = Date.now(), appToken = process.env.LAND_APP_TOKEN || "", dryRun = false, mergeCandidates }) {
  const repo = context.repo;
  const failures = [];
  const attempt = async (label, action) => {
    try {
      return await action();
    } catch (error) {
      failures.push(`${label}: ${error.message}`);
      core.warning(`${label}: ${error.message}`);
      return undefined;
    }
  };
  const state = await readState(github, repo);
  const stalledState = { ...(state.stalled || {}) };
  const tried = { ...(state.jsonTried || {}) };
  const examined = [...(state.examinedRuns || [])];
  const { prs, defaultBranch, mainSha, autoMergeAllowed } = await readPrs(github, repo, now);
  const team = loadTeam();
  let newFlags = 0;
  const verdicts = new Map(prs.map((pr) => [pr.number, gate.evaluate(pr)]));
  const actions = [];

  const bases = [...new Set(prs.map((pr) => pr.base).filter((base) => base !== defaultBranch))].slice(0, 50);
  if (bases.length) {
    const { query, variables } = mergedBasesQuery(bases);
    const data = await github.graphql(query, { owner: repo.owner, name: repo.repo, ...variables });
    const merged = new Set(bases.filter((base, index) => data.repository[`b${index}`].nodes.some((node) => node.baseRefName === defaultBranch)));
    for (const pr of retargets(prs, merged, defaultBranch)) {
      if (dryRun) {
        actions.push({ number: pr.number, action: "retarget", from: pr.base });
        continue;
      }
      await attempt(`retarget #${pr.number}`, async () => {
        await github.rest.pulls.update({ owner: repo.owner, repo: repo.repo, pull_number: pr.number, base: defaultBranch });
        await github.rest.issues.createComment({ owner: repo.owner, repo: repo.repo, issue_number: pr.number, body: `${RETARGET_MARKER}\n\`${pr.base}\` already landed in \`${defaultBranch}\`, so this PR now targets \`${defaultBranch}\`. Merge \`${defaultBranch}\` into it if GitHub shows conflicts from the squashed base.` });
        actions.push({ number: pr.number, action: "retarget", from: pr.base });
        pr.base = defaultBranch;
      });
    }
  }

  const flaky = loadFlaky(now);
  if (flaky.expired.length) core.warning(`Expired flaky.json entries, no longer retried: ${flaky.expired.map((entry) => `#${entry.issue}`).join(", ")}`);
  if (flaky.active.length && !dryRun) {
    const rerun = await attempt("flaky re-runs", () => rerunFlakes(github, repo, failedRuns(prs, examined), flaky.active, examined, core));
    for (const item of rerun || []) actions.push({ number: item.number, action: "rerun", runId: item.runId, issue: item.issue });
  }

  const candidates = jsonCandidates(prs, tried, mainSha);
  if (candidates.length && appToken && !dryRun) {
    const merge = mergeCandidates || require("./merge-main.cjs").mergeCandidates;
    const root = fs.mkdtempSync(path.join(os.tmpdir(), "land-merge-"));
    const results = merge({ candidates, remote: `https://github.com/${repo.owner}/${repo.repo}.git`, token: appToken, defaultBranch, root });
    fs.rmSync(root, { recursive: true, force: true });
    for (const result of results) {
      tried[result.number] = { key: `${result.head}:${mainSha}`, outcome: result.outcome, detail: result.detail || "" };
      actions.push({ number: result.number, action: `json-${result.outcome}`, detail: result.detail || "" });
      if (result.outcome === "merged") {
        await attempt(`merge note #${result.number}`, () =>
          github.rest.issues.createComment({
            owner: repo.owner,
            repo: repo.repo,
            issue_number: result.number,
            body: `${MERGED_MARKER}\nMerged \`${defaultBranch}\` into this branch (${result.head.slice(0, 9)}) because its only conflicts were in JSON registries: ${result.files.map((file) => `\`${file}\``).join(", ")}. Pull before your next push: \`git pull --no-rebase\`.`,
          }),
        );
      }
    }
  } else if (candidates.length) {
    core.info(`JSON merge candidates waiting for the ardia-agents App: ${candidates.map((candidate) => `#${candidate.number}`).join(", ")}`);
  }

  if (!dryRun) await attempt("stalled label", () => ensureLabel(github, repo, STALLED_SPEC));
  const entries = [];
  for (const pr of prs) {
    const verdict = verdicts.get(pr.number);
    const jsonAttempt = tried[pr.number] && tried[pr.number].key === `${pr.head}:${mainSha}` ? tried[pr.number] : null;
    const reasons = stalledReasons(pr, verdict, defaultBranch, jsonAttempt, { team, autoMergeAllowed });
    const previous = stalledState[pr.number];
    let plan = stalledPlan(pr, reasons, previous, now);
    if (plan.action === "flag" && !pr.labels.includes(STALLED) && !previous) {
      if (newFlags >= MAX_NEW_FLAGS) plan = { action: "none" };
      else newFlags += 1;
    }
    if (plan.action !== "none" && !dryRun) {
      await attempt(`stalled #${pr.number}`, async () => {
        const next = await applyStalled(github, repo, pr, plan, previous, core);
        if (next) stalledState[pr.number] = next;
        else delete stalledState[pr.number];
      });
    }
    if (plan.action !== "none") actions.push({ number: pr.number, action: plan.action === "flag" ? "stalled" : "unstalled" });
    entries.push(boardEntry(pr, verdict, reasons, stalledState[pr.number]));
  }

  const open = new Set(prs.map((pr) => String(pr.number)));
  for (const number of Object.keys(stalledState)) if (!open.has(number)) delete stalledState[number];
  for (const number of Object.keys(tried)) if (!open.has(number)) delete tried[number];
  const board = {
    version: BOARD_VERSION,
    generatedAt: new Date(now).toISOString(),
    defaultBranch,
    mainSha,
    prs: entries,
    actions,
    state: { stalled: stalledState, jsonTried: tried, examinedRuns: examined.slice(-EXAMINED_KEEP), generatedAt: new Date(now).toISOString() },
  };
  if (dryRun) core.info(JSON.stringify({ actions, prs: entries.length }, null, 1));
  else await writeBoard(github, repo, board);
  if (failures.length) throw new Error(`The shepherd finished with ${failures.length} failure(s): ${failures.join("; ")}`);
  return board;
}

module.exports = {
  STALLED,
  STALLED_MARKER,
  BOARD_BRANCH,
  BOARD_FILE,
  BOARD_VERSION,
  QUIET_MS,
  MAX_FLAKY_DAYS,
  MAX_NEW_FLAGS,
  describe,
  parseTeam,
  nodeContexts,
  stalledReasons,
  stalledPlan,
  reasonsKey,
  validateFlaky,
  matchFlake,
  failedRuns,
  jsonCandidates,
  retargets,
  mergedBasesQuery,
  boardEntry,
  readPrs,
  writeBoard,
  run,
};
