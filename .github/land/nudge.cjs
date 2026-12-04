const FRESH_MS = 5 * 60 * 1000;
const SHEPHERD_WORKFLOW = "pr-shepherd.yml";
const LAND_WORKFLOW = "land.yml";

function boardAgeMs(boardWrittenAt, now) {
  const text = String(boardWrittenAt ?? "").trim();
  if (!/^\d{1,12}$/.test(text)) return null;
  return now - Number(text) * 1000;
}

function describeAge(age) {
  if (age === null) return "missing";
  if (age < 0) return `dated ${Math.round(-age / 60000)} min in the future`;
  return `${Math.round(age / 60000)} min old`;
}

async function run({ github, context, core, boardWrittenAt, now = Date.now() }) {
  const age = boardAgeMs(boardWrittenAt, now);
  if (age !== null && Math.abs(age) < FRESH_MS) {
    core.info(`The PR board is ${Math.round(age / 1000)} s old, fresh enough: nothing to nudge.`);
    return { action: "fresh", age };
  }
  const { owner, repo } = context.repo;
  const ref = context.payload?.repository?.default_branch;
  if (!ref) throw new Error("The event doesn't name the repository's default branch");
  const since = new Date(now - FRESH_MS).toISOString();
  const { data } = await github.rest.actions.listWorkflowRuns({ owner, repo, workflow_id: SHEPHERD_WORKFLOW, created: `>=${since}`, per_page: 1 });
  const recent = (data.workflow_runs || [])[0];
  if (recent) {
    core.info(`The PR board is ${describeAge(age)}, but shepherd run ${recent.id} (${recent.status}) started in the last 5 minutes: nothing to nudge.`);
    return { action: "running", age, runId: recent.id };
  }
  await Promise.all([
    github.rest.actions.createWorkflowDispatch({ owner, repo, workflow_id: SHEPHERD_WORKFLOW, ref }),
    github.rest.actions.createWorkflowDispatch({ owner, repo, workflow_id: LAND_WORKFLOW, ref, inputs: { sha: "" } }),
  ]);
  core.info(`The PR board is ${describeAge(age)} and no shepherd run started in the last 5 minutes: dispatched ${SHEPHERD_WORKFLOW} and the ${LAND_WORKFLOW} sweep on ${ref}.`);
  return { action: "dispatched", age };
}

module.exports = { FRESH_MS, SHEPHERD_WORKFLOW, LAND_WORKFLOW, boardAgeMs, run };
