const GATE = "Land gate";
const GATE_WORKFLOW = "Land";
const ACTIONS_APP = "github-actions";
const ANCHOR_WORKFLOW = "Conventions";
const ANCHOR_EVENT = "pull_request";
const TRUSTED = "vouch:trusted";
const GREPTILE_APP = "greptile-apps";
const GREPTILE_CHECK = "Greptile Review";
const HOLD = "hold";
const LAND = "land";
const GREPTILE_WAIVED = "greptile-waived";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const LABEL_SPECS = [
  { name: LAND, color: "0e8a16", description: "The author says this PR is done: the Land gate may pass and auto-merge may land it" },
  { name: HOLD, color: "d93f0b", description: "Don't merge yet: the Land gate fails while this label is on" },
  { name: GREPTILE_WAIVED, color: "ededed", description: "Land without a Greptile review of the head" },
];
const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "STALE"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);
const PENDING_STATES = new Set(["PENDING", "EXPECTED"]);
const CONTEXT_PAGE = 100;
const SUITE_PAGE = 100;
const LABEL_PAGE = 100;
const CLOSING_PAGE = 10;
const BODY_REFERENCE_LIMIT = 20;
const MAX_ISSUE_NUMBER = 2147483647;
const SWEEP_PAGE = 20;
const LIST_PAGE = 100;
const LIST_READ_LIMIT = 20;
const TITLE_LIMIT = 120;
const SWEEP_DAYS = 3;
const DAY_MS = 24 * 60 * 60 * 1000;
const STATE_ORDER = { success: 0, pending: 1, failure: 2 };
const CLOSING_REFERENCE = /(?:^|[^A-Za-z0-9_])(?:close[sd]?|fix(?:e[sd])?|resolve[sd]?):?[^\S\n]+#(\d+)/gim;
const NO_ISSUE = "Closes no issue";
const ISSUE_UNCHECKED = "Couldn't check which issue it closes";
const SIBLINGS_UNCHECKED = "Couldn't read every PR sharing this head";
const METADATA_CHANGED = "Checking updated pull request metadata";
const ISSUE_FIELDS = `baseRefName body baseRepository { defaultBranchRef { name } } closingIssuesReferences(first: ${CLOSING_PAGE}) { totalCount nodes { number } }`;

const CONTEXT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun { databaseId name status conclusion title checkSuite { databaseId app { slug } workflowRun { databaseId event workflow { name } } } }
    ... on StatusContext { context state }
  }`;

const SUITE_FIELDS = `checkSuites(first: ${SUITE_PAGE}) { totalCount nodes { databaseId status conclusion app { slug } workflowRun { databaseId event workflow { name } } } }`;

const PULL_FIELDS = `
  number state isDraft headRefOid updatedAt ${ISSUE_FIELDS}
  labels(first: ${LABEL_PAGE}) { totalCount nodes { name } }
  commits(last: 1) { nodes { commit { oid ${SUITE_FIELDS} statusCheckRollup { contexts(first: ${CONTEXT_PAGE}, after: $after) { ${CONTEXT_FIELDS} } } } } }`;

const PULL_QUERY = `query($owner: String!, $name: String!, $number: Int!, $after: String) {
  repository(owner: $owner, name: $name) { pullRequest(number: $number) { ${PULL_FIELDS} } }
}`;

const SWEEP_QUERY = `query($owner: String!, $name: String!, $cursor: String, $after: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${SWEEP_PAGE}, after: $cursor, orderBy: { field: UPDATED_AT, direction: DESC }) {
      pageInfo { hasNextPage endCursor }
      nodes { ${PULL_FIELDS} }
    }
  }
}`;

const LIST_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: ${LIST_PAGE}, after: $cursor, orderBy: { field: CREATED_AT, direction: ASC }) {
      pageInfo { hasNextPage endCursor }
      nodes { number headRefOid autoMergeRequest { enabledAt } }
    }
  }
}`;

function normalizeContext(node) {
  if (!node) return null;
  if (node.__typename === "CheckRun") {
    const suite = node.checkSuite || {};
    const run = suite.workflowRun || null;
    return {
      kind: "check",
      id: node.databaseId || 0,
      suiteId: suite.databaseId || 0,
      app: (suite.app && suite.app.slug) || "",
      workflow: (run && run.workflow && run.workflow.name) || "",
      event: (run && run.event) || "",
      runId: (run && run.databaseId) || 0,
      name: node.name || "",
      status: node.status || "",
      conclusion: node.conclusion || "",
      title: node.title || "",
    };
  }
  if (node.__typename === "StatusContext") return { kind: "status", name: node.context || "", state: node.state || "" };
  return null;
}

function normalizeSuite(node) {
  if (!node) return null;
  const run = node.workflowRun || null;
  return {
    id: node.databaseId || 0,
    status: node.status || "",
    conclusion: node.conclusion || "",
    app: (node.app && node.app.slug) || "",
    workflow: (run && run.workflow && run.workflow.name) || "",
    event: (run && run.event) || "",
    hasRun: Boolean(run),
    runId: (run && run.databaseId) || 0,
  };
}

function closingIssueNumbers(body) {
  const numbers = new Set();
  for (const match of String(body || "").matchAll(CLOSING_REFERENCE)) numbers.add(Number(match[1]));
  return [...numbers].sort((a, b) => a - b);
}

function issueFacts(node) {
  const references = node && node.closingIssuesReferences;
  const defaultBranch = node && node.baseRepository && node.baseRepository.defaultBranchRef && node.baseRepository.defaultBranchRef.name;
  const unavailable = { state: "unknown", detail: "its closing issue references weren't read" };
  if (!references || !Array.isArray(references.nodes) || !Number.isInteger(references.totalCount) || references.totalCount < 0 || typeof node.baseRefName !== "string" || !defaultBranch) return unavailable;
  const linked = references.nodes.filter((issue) => issue && Number.isInteger(issue.number) && issue.number > 0).map((issue) => issue.number);
  if (linked.length) return { state: "linked", numbers: linked };
  if (references.totalCount > 0) return { state: "unreadable", count: references.totalCount };
  if (node.baseRefName === defaultBranch) return { state: "missing" };
  if (typeof node.body !== "string") return unavailable;
  const numbers = closingIssueNumbers(node.body).filter((number) => number > 0 && number <= MAX_ISSUE_NUMBER);
  if (!numbers.length) return { state: "missing", base: node.baseRefName };
  return { state: "lookup", base: node.baseRefName, numbers };
}

function issueQuery(numbers) {
  const fields = numbers.map((number, index) => `i${index}: issueOrPullRequest(number: ${number}) { __typename }`);
  return `query($owner: String!, $name: String!) { repository(owner: $owner, name: $name) { ${fields.join(" ")} } }`;
}

async function readIssueKinds(github, repo, numbers) {
  let data;
  const missing = new Set();
  try {
    data = await github.graphql(issueQuery(numbers), { owner: repo.owner, name: repo.repo });
  } catch (error) {
    const errors = error && Array.isArray(error.errors) ? error.errors : [];
    const aliases = new Set(numbers.map((_, index) => `i${index}`));
    if (!errors.length || !error.data || !errors.every((item) => item && item.type === "NOT_FOUND" && item.path?.length === 2 && item.path[0] === "repository" && aliases.has(item.path[1]))) throw error;
    for (const item of errors) missing.add(item.path[1]);
    data = error.data;
  }
  const repository = (data && data.repository) || {};
  return numbers.map((_, index) => {
    const alias = `i${index}`;
    const kind = repository[alias]?.__typename;
    if (kind === "Issue" || kind === "PullRequest") return kind;
    return missing.has(alias) && repository[alias] === null ? "Missing" : "Unknown";
  });
}

async function resolveIssue(github, repo, pull, cache = new Map()) {
  if (!pull || !pull.issue || pull.issue.state !== "lookup") return pull;
  const { base, numbers } = pull.issue;
  const checked = numbers.slice(0, BODY_REFERENCE_LIMIT);
  const key = checked.join(",");
  if (!cache.has(key)) cache.set(key, readIssueKinds(github, repo, checked));
  let kinds;
  try {
    kinds = await cache.get(key);
  } catch (error) {
    return { ...pull, issue: { state: "unknown", detail: String((error && error.message) || error).slice(0, 200) } };
  }
  const issues = checked.filter((number, index) => kinds[index] === "Issue");
  if (issues.length) return { ...pull, issue: { state: "linked", numbers: issues } };
  if (kinds.includes("Unknown")) return { ...pull, issue: { state: "unknown", detail: "GitHub didn't return every issue lookup result" } };
  const why = checked.map((number, index) => (kinds[index] === "PullRequest" ? `#${number} is a pull request` : `#${number} doesn't exist`));
  if (numbers.length > checked.length) why.push(`it names ${numbers.length} and only the first ${BODY_REFERENCE_LIMIT} were checked`);
  return { ...pull, issue: { state: "missing", base, why } };
}

function issueReason(issue) {
  if (!issue || issue.state === "unknown" || issue.state === "lookup") {
    const detail = issue && issue.state === "unknown" ? issue.detail : "its description's references weren't looked up";
    return { wait: `${ISSUE_UNCHECKED}: ${detail}` };
  }
  if (issue.state === "linked") return {};
  if (issue.state === "unreadable") return { fail: `${NO_ISSUE} it can read: GitHub counts ${issue.count} closing issue(s) the gate couldn't read; close an issue in this repository` };
  if (!issue.base) return { fail: `${NO_ISSUE}: open one first, then put \`Closes #<issue>\` in the PR description (CONTRIBUTING.md, Pull requests)` };
  const why = issue.why && issue.why.length ? ` (${issue.why.join(", ")})` : "";
  return { fail: `${NO_ISSUE}: it's based on \`${issue.base}\`, where GitHub links none, so its description needs \`Closes #<issue>\` naming an issue in this repository${why}` };
}

function isGateRun(context) {
  return context.kind === "check" && context.app === ACTIONS_APP && context.name === GATE;
}

function isOwnWorkflow(context) {
  return context.app === ACTIONS_APP && context.workflow === GATE_WORKFLOW;
}

function label(context) {
  return context.workflow ? `${context.workflow} / ${context.name}` : context.name;
}

function latestContexts(contexts) {
  const newestSuite = new Map();
  for (const context of contexts) {
    if (!context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow) continue;
    const key = `${context.workflow}\u0000${context.event}`;
    newestSuite.set(key, Math.max(newestSuite.get(key) || 0, context.suiteId || 0));
  }
  contexts = contexts.filter((context) => !context || context.kind !== "check" || context.app !== ACTIONS_APP || !context.workflow || (context.suiteId || 0) === newestSuite.get(`${context.workflow}\u0000${context.event}`));
  const groups = new Map();
  for (const context of contexts) {
    if (!context || isGateRun(context) || (context.kind === "check" && isOwnWorkflow(context))) continue;
    const key = context.kind === "check" ? `check\u0000${context.app}\u0000${context.workflow}\u0000${context.name}` : `status\u0000${context.name}`;
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(context);
  }
  const latest = [];
  for (const group of groups.values()) {
    if (group[0].kind === "status") {
      latest.push(group[group.length - 1]);
      continue;
    }
    const newest = group.reduce((best, context) => (context.id > best.id ? context : best));
    latest.push(...group.filter((context) => context === newest || (newest.suiteId && context.suiteId === newest.suiteId)));
  }
  return latest;
}

function latestGateRun(contexts) {
  let gate = null;
  for (const context of contexts) {
    if (context && isGateRun(context) && (!gate || context.id > gate.id)) gate = context;
  }
  return gate;
}

function evaluate({ isDraft = false, labels = [], contexts = [], suites = [], complete = true, labelsComplete = true, suitesComplete = true, issue = null }) {
  const names = new Set(labels);
  const failures = [];
  const waits = [];
  if (names.has(HOLD)) failures.push(`On hold: remove the \`${HOLD}\` label to land`);
  const closes = issueReason(issue);
  if (closes.fail) failures.push(closes.fail);
  if (closes.wait) waits.push(closes.wait);
  if (!names.has(LAND)) failures.push(`Not in the merge queue: its author adds the \`${LAND}\` label (\`scripts/agent/land <pr>\`) once it's done`);
  if (names.has(DENOUNCED)) failures.push("The author is denounced");
  if (names.has(UNVOUCHED)) failures.push("An unvouched author's PR lands only by a maintainer's hand");
  else if (!names.has(TRUSTED) && !names.has(DENOUNCED)) waits.push("Vouch hasn't labelled the author yet");
  if (isDraft) waits.push("Draft: mark it ready for review");
  if (!complete) waits.push(`More than ${CONTEXT_PAGE} checks and the rest couldn't be read`);
  if (!labelsComplete) waits.push(`More than ${LABEL_PAGE} labels, so a hold could be missed`);
  if (!suitesComplete) waits.push(`More than ${SUITE_PAGE} check suites and the rest couldn't be read`);

  const waived = names.has(GREPTILE_WAIVED);
  const isGreptile = (context) => context.kind === "check" && context.app === GREPTILE_APP && context.name === GREPTILE_CHECK;
  const latest = latestContexts(contexts).filter((context) => !(waived && isGreptile(context)));
  const failed = new Set();
  const running = new Set();
  for (const context of latest) {
    if (context.kind === "check") {
      if (context.status !== "COMPLETED") running.add(label(context));
      else if (FAILED_CONCLUSIONS.has(context.conclusion)) failed.add(label(context));
    } else if (FAILED_STATES.has(context.state)) failed.add(label(context));
    else if (PENDING_STATES.has(context.state)) running.add(label(context));
  }
  const actionSuites = suites.filter((suite) => suite && suite.app === ACTIONS_APP && suite.hasRun);
  const newestSuites = new Map();
  for (const suite of actionSuites) {
    const key = `${suite.workflow}\u0000${suite.event}`;
    if (!newestSuites.has(key) || suite.id > newestSuites.get(key).id) newestSuites.set(key, suite);
  }
  const blockingSuites = [...newestSuites.values()].filter((suite) => !isOwnWorkflow(suite) || suite.conclusion === "STARTUP_FAILURE");
  const unfinished = blockingSuites.filter((suite) => suite.status !== "COMPLETED");
  for (const suite of blockingSuites) {
    if (suite.status !== "COMPLETED" || !FAILED_CONCLUSIONS.has(suite.conclusion)) continue;
    const workflow = suite.workflow || "a workflow";
    if (suite.conclusion === "STARTUP_FAILURE") failed.add(`${workflow} didn't start (${suite.runId ? `run ${suite.runId}: ` : ""}a workflow file error or an Actions policy can stop a run before its jobs)`);
    else if (!latest.some((context) => context.kind === "check" && context.suiteId === suite.id)) failed.add(`${workflow} (no jobs ran)`);
  }
  const runningWorkflows = new Set(latest.filter((context) => context.kind === "check" && context.status !== "COMPLETED").map((context) => context.workflow));
  for (const suite of unfinished) if (!runningWorkflows.has(suite.workflow)) running.add(`${suite.workflow || "a workflow"} (starting)`);
  if (failed.size) failures.push(`Failed: ${[...failed].sort().join(", ")}`);
  if (running.size) waits.push(`Running: ${[...running].sort().join(", ")}`);

  const anchor = latest.filter((context) => context.kind === "check" && context.app === ACTIONS_APP && context.workflow === ANCHOR_WORKFLOW && context.event === ANCHOR_EVENT);
  if (!anchor.length) waits.push(`${ANCHOR_WORKFLOW} hasn't started on this head (a fork's workflows wait for a maintainer's approval)`);
  else if (anchor.every((context) => context.status === "COMPLETED") && !anchor.some((context) => context.conclusion === "SUCCESS")) failures.push(`${ANCHOR_WORKFLOW} didn't run on this head`);

  if (!waived) {
    const greptile = latest.filter(isGreptile);
    if (!greptile.length) waits.push(`Greptile hasn't reviewed this head (add \`${GREPTILE_WAIVED}\` to land without it)`);
    else if (greptile.every((context) => context.status === "COMPLETED") && !greptile.every((context) => context.conclusion === "SUCCESS")) {
      const conclusion = greptile.map((context) => context.conclusion || "no result").join(", ").toLowerCase();
      failures.push(`Greptile's review ended ${conclusion}: ask it to review again, or add \`${GREPTILE_WAIVED}\``);
    }
  }

  const state = failures.length ? "failure" : waits.length ? "pending" : "success";
  return { state, reasons: [...failures, ...waits] };
}

function combineVerdicts(entries) {
  if (entries.length === 1) return entries[0][1];
  let state = "success";
  const reasons = [];
  for (const [number, verdict] of entries) {
    if (STATE_ORDER[verdict.state] > STATE_ORDER[state]) state = verdict.state;
    for (const reason of verdict.reasons) reasons.push(`#${number}: ${reason}`);
  }
  return { state, reasons };
}

function gateTitle(verdict) {
  if (verdict.state === "success") return "Ready to land";
  const first = verdict.reasons[0] || "";
  const more = verdict.reasons.length > 1 ? ` (+${verdict.reasons.length - 1} more)` : "";
  const prefix = verdict.state === "failure" ? "Blocked: " : "Waiting: ";
  const room = TITLE_LIMIT - prefix.length - more.length;
  const text = first.length > room ? `${first.slice(0, Math.max(0, room - 1))}…` : first;
  return `${prefix}${text}${more}`;
}

function gateSummary(verdict) {
  if (verdict.state === "success") return "Every check passed, it closes an issue, Greptile reviewed this head and nothing holds it. Auto-merge lands it once its conversations are resolved.";
  return verdict.reasons.map((reason) => `- ${reason}`).join("\n");
}

function gatePlan(verdict, previous) {
  const title = gateTitle(verdict);
  const status = verdict.state === "pending" ? "in_progress" : "completed";
  const conclusion = verdict.state === "pending" ? null : verdict.state;
  if (previous) {
    const previousStatus = previous.status === "COMPLETED" ? "completed" : "in_progress";
    const previousConclusion = previous.conclusion ? previous.conclusion.toLowerCase() : null;
    if (previousStatus === status && previousConclusion === conclusion && previous.title === title) return { action: "none", title };
    if (previousStatus === "in_progress") return { action: "update", id: previous.id, status, conclusion, title };
  }
  return { action: "create", status, conclusion, title };
}

function commitOf(node) {
  return (node.commits && node.commits.nodes[0] && node.commits.nodes[0].commit) || null;
}

function toPull(node, contexts, complete) {
  const commit = commitOf(node);
  const suites = (commit && commit.checkSuites) || { totalCount: 0, nodes: [] };
  return {
    ...node,
    number: node.number,
    state: node.state,
    isDraft: node.isDraft,
    head: node.headRefOid,
    labels: node.labels.nodes.map((labelNode) => labelNode.name),
    labelsComplete: node.labels.totalCount === undefined || node.labels.totalCount <= node.labels.nodes.length,
    suites: suites.nodes.map(normalizeSuite).filter(Boolean),
    suitesComplete: suites.totalCount === undefined || suites.totalCount <= suites.nodes.length,
    contexts: contexts.filter(Boolean),
    complete,
    issue: issueFacts(node),
  };
}

function pullFromSweepNode(node) {
  const commit = commitOf(node);
  if (!commit) return toPull(node, [], true);
  if (commit.oid !== node.headRefOid) return null;
  const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
  if (!connection) return toPull(node, [], true);
  if (connection.pageInfo.hasNextPage) return null;
  return toPull(node, connection.nodes.map(normalizeContext), true);
}

async function readPull(github, repo, number, cache) {
  const pull = await readPullContexts(github, repo, number);
  return pull && resolveIssue(github, repo, pull, cache);
}

async function readPullContexts(github, repo, number) {
  let after = null;
  let pull = null;
  const contexts = [];
  for (let page = 0; page < 5; page += 1) {
    const data = await github.graphql(PULL_QUERY, { owner: repo.owner, name: repo.repo, number, after });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node) return null;
    if (pull && node.headRefOid !== pull.headRefOid) return toPull(node, [], false);
    pull = node;
    const commit = commitOf(node);
    if (!commit) return toPull(pull, contexts, false);
    if (commit.oid !== pull.headRefOid) return toPull(pull, contexts, false);
    const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
    if (!connection) return toPull(pull, contexts, after === null);
    contexts.push(...connection.nodes.map(normalizeContext));
    if (connection.pageInfo?.hasNextPage === false) return toPull(pull, contexts, true);
    if (!connection.pageInfo?.endCursor || connection.pageInfo.endCursor === after) break;
    after = connection.pageInfo.endCursor;
  }
  return toPull(pull, contexts, false);
}

async function writeGate(github, repo, sha, contexts, verdict, core, label) {
  const plan = gatePlan(verdict, latestGateRun(contexts));
  if (plan.action === "none") return plan;
  const output = { title: plan.title, summary: gateSummary(verdict) };
  if (plan.action === "update") {
    const params = { owner: repo.owner, repo: repo.repo, check_run_id: plan.id, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.update(params);
  } else {
    const params = { owner: repo.owner, repo: repo.repo, name: GATE, head_sha: sha, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    const { data } = await github.rest.checks.create(params);
    plan.id = data.id;
  }
  if (core) core.info(`${label} ${sha.slice(0, 9)}: ${plan.action} ${plan.title}`);
  return plan;
}

async function listOpenPulls(github, repo) {
  const byHead = new Map();
  const seenNumbers = new Set();
  const seenCursors = new Set();
  let complete = true;
  let cursor = null;
  for (let page = 0; page < LIST_READ_LIMIT; page += 1) {
    const data = await github.graphql(LIST_QUERY, { owner: repo.owner, name: repo.repo, cursor });
    const connection = data?.repository?.pullRequests;
    if (!Array.isArray(connection?.nodes)) break;
    for (const node of connection.nodes) {
      if (!node || !Number.isInteger(node.number) || node.number <= 0 || !/^[0-9a-f]{40}$/.test(node.headRefOid || "") || seenNumbers.has(node.number)) {
        complete = false;
        continue;
      }
      seenNumbers.add(node.number);
      if (!byHead.has(node.headRefOid)) byHead.set(node.headRefOid, []);
      byHead.get(node.headRefOid).push(node);
    }
    const info = connection.pageInfo;
    if (info?.hasNextPage === false) return { byHead, complete };
    if (info?.hasNextPage !== true || !info.endCursor || seenCursors.has(info.endCursor)) break;
    cursor = info.endCursor;
    seenCursors.add(cursor);
  }
  return { byHead, complete: false };
}

function withSiblingRead(verdict, complete) {
  if (complete) return verdict;
  return { state: verdict.state === "success" ? "pending" : verdict.state, reasons: [...verdict.reasons, SIBLINGS_UNCHECKED] };
}

async function readHeadPulls(github, repo, sha, open, cached, issueCache, known = []) {
  const listed = new Set((open.byHead.get(sha) || []).map((node) => node.number));
  const numbers = [...new Set([...listed, ...known, ...cached.keys()])].sort((a, b) => a - b);
  const pulls = [];
  let complete = open.complete;
  for (const number of numbers) {
    const pull = cached.has(number)
      ? await resolveIssue(github, repo, cached.get(number), issueCache)
      : await readPull(github, repo, number, issueCache);
    if (!pull || pull.number !== number || !["OPEN", "CLOSED", "MERGED"].includes(pull.state) || !/^[0-9a-f]{40}$/.test(pull.head || "")) complete = false;
    else if (pull.state === "OPEN" && pull.head === sha) {
      pulls.push(pull);
      if (!listed.has(number)) complete = false;
    }
  }
  return { pulls, complete };
}

function headVerdict({ pulls, complete }) {
  return withSiblingRead(combineVerdicts(pulls.map((pull) => [pull.number, evaluate(pull)])), complete && pulls.length > 0);
}

async function verifyHead(github, repo, sha, numbers) {
  for (const number of numbers) {
    try {
      const { data } = await github.rest.pulls.get({ owner: repo.owner, repo: repo.repo, pull_number: number });
      if (data.state === "open" && data.head?.sha === sha) return true;
    } catch (error) {
      if (error.status !== 404) throw error;
    }
  }
  return false;
}

async function gateHead(github, repo, sha, known, core, { eventHead = false, edited = false } = {}) {
  if (!/^[0-9a-f]{40}$/.test(sha || "")) return null;
  const numbers = known || [];
  const label = numbers.map((number) => `#${number}`).join(",") || "Head";
  let pending = [];
  if (edited) {
    const plan = await writeGate(github, repo, sha, [], { state: "pending", reasons: [METADATA_CHANGED] }, core, label);
    pending = [{ kind: "check", app: ACTIONS_APP, name: GATE, id: plan.id, status: "IN_PROGRESS", title: plan.title }];
  }
  let listed = false;
  let read;
  try {
    const open = await listOpenPulls(github, repo);
    listed = open.byHead.has(sha);
    read = await readHeadPulls(github, repo, sha, open, new Map(), new Map(), numbers);
  } catch (error) {
    try {
      if (!edited && (eventHead || listed || await verifyHead(github, repo, sha, numbers))) {
        const verdict = { state: "pending", reasons: ["Couldn't read the metadata for this head"] };
        await writeGate(github, repo, sha, [], verdict, core, label);
      }
    } catch (pendingError) {
      throw new AggregateError([error, pendingError], `Land metadata read failed: ${error.message}. Couldn't publish a pending gate: ${pendingError.message}`);
    }
    throw error;
  }
  if (!read.pulls.length && (read.complete || !(eventHead || listed || await verifyHead(github, repo, sha, numbers)))) return null;
  const contexts = [...pending, ...read.pulls.flatMap((pull) => pull.contexts)];
  return writeGate(github, repo, sha, contexts, headVerdict(read), core, label);
}

function listedNumbers(listed, sha) {
  return (listed || []).filter((item) => item && item.head && item.head.sha === sha).map((item) => item.number);
}

async function sweep(github, repo, core, { now = Date.now(), dispatch }) {
  const since = now - SWEEP_DAYS * DAY_MS;
  const dispatched = [];
  const failed = [];
  const send = async (sha, label, numbers) => {
    try {
      await dispatch(sha, numbers);
      dispatched.push(sha);
      if (core) core.info(`${label} ${sha.slice(0, 9)}: verdict changed, gating it in its own run`);
    } catch (error) {
      failed.push(`${label}: ${error.message}`);
    }
  };
  let cursor = null;
  const byHead = new Map();
  for (let page = 0; page < 50; page += 1) {
    const data = await github.graphql(SWEEP_QUERY, { owner: repo.owner, name: repo.repo, cursor, after: null });
    const connection = data.repository.pullRequests;
    let older = false;
    for (const node of connection.nodes) {
      if (Date.parse(node.updatedAt) < since) {
        older = true;
        break;
      }
      if (!byHead.has(node.headRefOid)) byHead.set(node.headRefOid, []);
      byHead.get(node.headRefOid).push(node);
    }
    if (older || !connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  const open = await listOpenPulls(github, repo).catch((error) => {
    failed.push(`open PR list: ${error.message}`);
    return { byHead: new Map(), complete: false };
  });
  for (const [head, nodes] of open.byHead) {
    if (!byHead.has(head) && nodes.some((node) => node.autoMergeRequest)) byHead.set(head, []);
  }
  const issueCache = new Map();
  for (const [sha, nodes] of byHead) {
    const listed = (open.byHead.get(sha) || []).map((node) => node.number);
    const numbers = [...new Set([...nodes.map((node) => node.number), ...listed])];
    const label = numbers.map((number) => `#${number}`).join(",");
    const pulls = nodes.map(pullFromSweepNode);
    if (pulls.every(Boolean)) {
      try {
        const read = await readHeadPulls(github, repo, sha, open, new Map(pulls.map((pull) => [pull.number, pull])), issueCache);
        if (!read.pulls.length && read.complete) continue;
        const previous = latestGateRun(read.pulls.flatMap((pull) => pull.contexts));
        if (gatePlan(headVerdict(read), previous).action === "none") continue;
      } catch (error) {
        failed.push(`${label}: ${error.message}`);
      }
    }
    await send(sha, label, numbers);
  }
  if (failed.length) throw new Error(`The sweep couldn't check ${failed.length} head(s): ${failed.join("; ")}`);
  return dispatched;
}

function eventTargets(eventName, payload) {
  if (eventName === "pull_request_target") return { sha: payload.pull_request.head.sha, numbers: [payload.pull_request.number] };
  if (eventName === "workflow_run") return { sha: payload.workflow_run.head_sha, numbers: listedNumbers(payload.workflow_run.pull_requests, payload.workflow_run.head_sha) };
  if (eventName === "check_run") return { sha: payload.check_run.head_sha, numbers: listedNumbers(payload.check_run.pull_requests, payload.check_run.head_sha) };
  return { sweep: true };
}

async function ensureLabels(github, repo) {
  for (const spec of LABEL_SPECS) {
    try {
      await github.rest.issues.getLabel({ owner: repo.owner, repo: repo.repo, name: spec.name });
    } catch (error) {
      if (error.status !== 404) throw error;
      await github.rest.issues.createLabel({ owner: repo.owner, repo: repo.repo, ...spec });
    }
  }
}

function parseNumbers(text) {
  if (!text) return [];
  if (!/^\d{1,7}(,\d{1,7}){0,19}$/.test(text)) throw new Error(`"${String(text).slice(0, 60)}" isn't a list of PR numbers`);
  return text.split(",").map(Number);
}

async function run({ github, context, core, sha = "", numbers = "" }) {
  const repo = context.repo;
  if (sha) {
    if (!/^[0-9a-f]{40}$/.test(sha)) throw new Error(`"${sha.slice(0, 60)}" isn't a commit id`);
    await gateHead(github, repo, sha, parseNumbers(numbers), core);
    return;
  }
  const target = eventTargets(context.eventName, context.payload);
  if (target.sweep) {
    const ref = (context.payload.repository && context.payload.repository.default_branch) || "main";
    const dispatch = (head, known = []) => github.rest.actions.createWorkflowDispatch({ owner: repo.owner, repo: repo.repo, workflow_id: "land.yml", ref, inputs: { sha: head, numbers: known.slice(0, 20).join(",") } });
    await ensureLabels(github, repo);
    await sweep(github, repo, core, { dispatch });
    return;
  }
  const edited = context.eventName === "pull_request_target" && context.payload.action === "edited";
  await gateHead(github, repo, target.sha, target.numbers, core, { eventHead: true, edited });
}

module.exports = {
  GATE,
  GATE_WORKFLOW,
  ANCHOR_WORKFLOW,
  GREPTILE_APP,
  GREPTILE_CHECK,
  HOLD,
  LAND,
  GREPTILE_WAIVED,
  LABEL_SPECS,
  SWEEP_DAYS,
  CONTEXT_FIELDS,
  CONTEXT_PAGE,
  ISSUE_FIELDS,
  closingIssueNumbers,
  issueFacts,
  resolveIssue,
  normalizeContext,
  normalizeSuite,
  latestContexts,
  latestGateRun,
  evaluate,
  combineVerdicts,
  gateTitle,
  gatePlan,
  eventTargets,
  parseNumbers,
  toPull,
  pullFromSweepNode,
  readPull,
  listOpenPulls,
  readHeadPulls,
  headVerdict,
  gateHead,
  sweep,
  run,
};
