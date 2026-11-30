const GATE = "Land gate";
const GATE_WORKFLOW = "Land";
const ACTIONS_APP = "github-actions";
const ANCHOR_WORKFLOW = "Conventions";
const GREPTILE_APP = "greptile-apps";
const GREPTILE_CHECK = "Greptile Review";
const HOLD = "hold";
const GREPTILE_WAIVED = "greptile-waived";
const UNVOUCHED = "vouch:unvouched";
const DENOUNCED = "vouch:denounced";
const RUN_CI = "run-ci";
const LABEL_SPECS = [
  { name: HOLD, color: "d93f0b", description: "Don't merge yet: the Land gate fails while this label is on" },
  { name: GREPTILE_WAIVED, color: "ededed", description: "Land without a Greptile review of the head" },
];
const FAILED_CONCLUSIONS = new Set(["FAILURE", "TIMED_OUT", "CANCELLED", "ACTION_REQUIRED", "STARTUP_FAILURE", "STALE"]);
const FAILED_STATES = new Set(["FAILURE", "ERROR"]);
const PENDING_STATES = new Set(["PENDING", "EXPECTED"]);
const CONTEXT_PAGE = 100;
const SWEEP_PAGE = 20;
const TITLE_LIMIT = 120;
const SWEEP_DAYS = 3;
const DAY_MS = 24 * 60 * 60 * 1000;

const CONTEXT_FIELDS = `
  pageInfo { hasNextPage endCursor }
  nodes {
    __typename
    ... on CheckRun { databaseId name status conclusion title checkSuite { app { slug } workflowRun { workflow { name } } } }
    ... on StatusContext { context state }
  }`;

const PULL_FIELDS = `
  number state isDraft headRefOid updatedAt
  labels(first: 50) { nodes { name } }
  commits(last: 1) { nodes { commit { oid statusCheckRollup { contexts(first: ${CONTEXT_PAGE}, after: $after) { ${CONTEXT_FIELDS} } } } } }`;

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

const HEADS_QUERY = `query($owner: String!, $name: String!, $cursor: String) {
  repository(owner: $owner, name: $name) {
    pullRequests(states: OPEN, first: 100, after: $cursor) { pageInfo { hasNextPage endCursor } nodes { number headRefOid } }
  }
}`;

function normalizeContext(node) {
  if (!node) return null;
  if (node.__typename === "CheckRun") {
    const suite = node.checkSuite || {};
    return {
      kind: "check",
      id: node.databaseId || 0,
      app: (suite.app && suite.app.slug) || "",
      workflow: (suite.workflowRun && suite.workflowRun.workflow && suite.workflowRun.workflow.name) || "",
      name: node.name || "",
      status: node.status || "",
      conclusion: node.conclusion || "",
      title: node.title || "",
    };
  }
  if (node.__typename === "StatusContext") return { kind: "status", name: node.context || "", state: node.state || "" };
  return null;
}

function isGateRun(context) {
  return context.kind === "check" && context.app === ACTIONS_APP && !context.workflow && context.name === GATE;
}

function isOwnWorkflow(context) {
  return context.kind === "check" && context.app === ACTIONS_APP && context.workflow === GATE_WORKFLOW;
}

function label(context) {
  return context.workflow ? `${context.workflow} / ${context.name}` : context.name;
}

function latestContexts(contexts) {
  const latest = new Map();
  for (const context of contexts) {
    if (!context || isGateRun(context) || isOwnWorkflow(context)) continue;
    const key = context.kind === "check" ? `check\u0000${context.app}\u0000${context.workflow}\u0000${context.name}` : `status\u0000${context.name}`;
    const seen = latest.get(key);
    if (!seen || (context.id || 0) > (seen.id || 0)) latest.set(key, context);
  }
  return [...latest.values()];
}

function latestGateRun(contexts) {
  let gate = null;
  for (const context of contexts) {
    if (context && isGateRun(context) && (!gate || context.id > gate.id)) gate = context;
  }
  return gate;
}

function evaluate({ isDraft = false, labels = [], contexts = [], complete = true }) {
  const names = new Set(labels);
  const failures = [];
  const waits = [];
  if (names.has(HOLD)) failures.push(`On hold: remove the \`${HOLD}\` label to land`);
  if (names.has(DENOUNCED)) failures.push("The author is denounced");
  if (names.has(UNVOUCHED) && !names.has(RUN_CI)) failures.push("Waits for a maintainer to comment `vouch` or add `run-ci`");
  if (isDraft) waits.push("Draft: mark it ready for review");
  if (!complete) waits.push(`More than ${CONTEXT_PAGE} checks and the rest couldn't be read`);

  const latest = latestContexts(contexts);
  const failed = [];
  const running = [];
  for (const context of latest) {
    if (context.kind === "check") {
      if (context.status !== "COMPLETED") running.push(label(context));
      else if (FAILED_CONCLUSIONS.has(context.conclusion)) failed.push(label(context));
    } else if (FAILED_STATES.has(context.state)) failed.push(label(context));
    else if (PENDING_STATES.has(context.state)) running.push(label(context));
  }
  if (failed.length) failures.push(`Failed: ${failed.sort().join(", ")}`);
  if (running.length) waits.push(`Running: ${running.sort().join(", ")}`);

  if (!latest.some((context) => context.kind === "check" && context.app === ACTIONS_APP && context.workflow === ANCHOR_WORKFLOW)) {
    waits.push(`${ANCHOR_WORKFLOW} hasn't started on this head (a fork's workflows wait for a maintainer's approval)`);
  }

  if (!names.has(GREPTILE_WAIVED)) {
    const greptile = latest.find((context) => context.kind === "check" && context.app === GREPTILE_APP && context.name === GREPTILE_CHECK);
    if (!greptile) waits.push(`Greptile hasn't reviewed this head (add \`${GREPTILE_WAIVED}\` to land without it)`);
    else if (greptile.status === "COMPLETED" && greptile.conclusion === "SKIPPED") {
      failures.push(`Greptile skipped this head: ask it to review, or add \`${GREPTILE_WAIVED}\``);
    }
  }

  const state = failures.length ? "failure" : waits.length ? "pending" : "success";
  return { state, reasons: [...failures, ...waits] };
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
  if (verdict.state === "success") return "Every check passed, Greptile reviewed this head and nothing holds it. Auto-merge lands it once its conversations are resolved.";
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

async function readPull(github, repo, number) {
  let after = null;
  let pull = null;
  const contexts = [];
  for (let page = 0; page < 5; page += 1) {
    const data = await github.graphql(PULL_QUERY, { owner: repo.owner, name: repo.repo, number, after });
    const node = data && data.repository && data.repository.pullRequest;
    if (!node) return null;
    pull = pull || node;
    const commit = node.commits.nodes[0] && node.commits.nodes[0].commit;
    if (!commit) return toPull(pull, contexts, true);
    if (commit.oid !== pull.headRefOid) return toPull(pull, contexts, false);
    const connection = commit.statusCheckRollup && commit.statusCheckRollup.contexts;
    if (!connection) return toPull(pull, contexts, true);
    contexts.push(...connection.nodes.map(normalizeContext));
    if (!connection.pageInfo.hasNextPage) return toPull(pull, contexts, true);
    after = connection.pageInfo.endCursor;
  }
  return toPull(pull, contexts, false);
}

function toPull(node, contexts, complete) {
  return {
    number: node.number,
    state: node.state,
    isDraft: node.isDraft,
    head: node.headRefOid,
    labels: node.labels.nodes.map((labelNode) => labelNode.name),
    contexts: contexts.filter(Boolean),
    complete,
  };
}

function pullFromSweepNode(node) {
  const commit = node.commits.nodes[0] && node.commits.nodes[0].commit;
  const connection = commit && commit.statusCheckRollup && commit.statusCheckRollup.contexts;
  if (connection && connection.pageInfo.hasNextPage) return null;
  return toPull(node, connection ? connection.nodes.map(normalizeContext) : [], true);
}

async function writeGate(github, repo, pull, verdict, core) {
  const plan = gatePlan(verdict, latestGateRun(pull.contexts));
  const output = { title: plan.title, summary: gateSummary(verdict) };
  if (plan.action === "none") return plan;
  if (plan.action === "update") {
    const params = { owner: repo.owner, repo: repo.repo, check_run_id: plan.id, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.update(params);
  } else {
    const params = { owner: repo.owner, repo: repo.repo, name: GATE, head_sha: pull.head, status: plan.status, output };
    if (plan.conclusion) params.conclusion = plan.conclusion;
    await github.rest.checks.create(params);
  }
  if (core) core.info(`#${pull.number} ${pull.head.slice(0, 9)}: ${plan.action} ${plan.title}`);
  return plan;
}

async function gatePull(github, repo, pull, core) {
  if (!pull || pull.state !== "OPEN") return null;
  const verdict = evaluate(pull);
  return writeGate(github, repo, pull, verdict, core);
}

async function pullsForHead(github, repo, sha, listed) {
  const numbers = (listed || []).filter((item) => item && item.head && item.head.sha === sha).map((item) => item.number);
  if (numbers.length) return numbers;
  const found = [];
  let cursor = null;
  for (let page = 0; page < 10; page += 1) {
    const data = await github.graphql(HEADS_QUERY, { owner: repo.owner, name: repo.repo, cursor });
    const connection = data.repository.pullRequests;
    for (const node of connection.nodes) if (node.headRefOid === sha) found.push(node.number);
    if (!connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  return found;
}

async function sweep(github, repo, core, now = Date.now()) {
  const since = now - SWEEP_DAYS * DAY_MS;
  let cursor = null;
  const results = [];
  const failed = [];
  for (let page = 0; page < 50; page += 1) {
    const data = await github.graphql(SWEEP_QUERY, { owner: repo.owner, name: repo.repo, cursor, after: null });
    const connection = data.repository.pullRequests;
    let older = false;
    for (const node of connection.nodes) {
      if (Date.parse(node.updatedAt) < since) {
        older = true;
        break;
      }
      try {
        const pull = pullFromSweepNode(node) || (await readPull(github, repo, node.number));
        results.push(await gatePull(github, repo, pull, core));
      } catch (error) {
        failed.push(`#${node.number}: ${error.message}`);
      }
    }
    if (older || !connection.pageInfo.hasNextPage) break;
    cursor = connection.pageInfo.endCursor;
  }
  if (failed.length) throw new Error(`The gate couldn't be written on ${failed.length} pull request(s): ${failed.join("; ")}`);
  return results;
}

function eventTargets(eventName, payload) {
  if (eventName === "pull_request_target") return { numbers: [payload.pull_request.number] };
  if (eventName === "workflow_run") return { sha: payload.workflow_run.head_sha, listed: payload.workflow_run.pull_requests };
  if (eventName === "check_run") return { sha: payload.check_run.head_sha, listed: payload.check_run.pull_requests };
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

async function run({ github, context, core }) {
  const repo = context.repo;
  const target = eventTargets(context.eventName, context.payload);
  if (target.sweep) {
    await ensureLabels(github, repo);
    await sweep(github, repo, core);
    return;
  }
  const numbers = target.numbers || (await pullsForHead(github, repo, target.sha, target.listed));
  for (const number of numbers) await gatePull(github, repo, await readPull(github, repo, number), core);
}

module.exports = {
  GATE,
  GATE_WORKFLOW,
  ANCHOR_WORKFLOW,
  GREPTILE_APP,
  GREPTILE_CHECK,
  HOLD,
  GREPTILE_WAIVED,
  LABEL_SPECS,
  SWEEP_DAYS,
  normalizeContext,
  latestContexts,
  latestGateRun,
  evaluate,
  gateTitle,
  gatePlan,
  eventTargets,
  readPull,
  pullsForHead,
  gatePull,
  sweep,
  run,
};
