#!/usr/bin/env node
// Checks that pull request runs can't write a cache that main, a release or another branch restores.
//
//   scripts/ci/cache-trust.mjs [repo root]
//
// Rules, for every workflow in .github/workflows and composite action in .github/actions:
// - In a job a pull request can run (its workflow has a pull_request or pull_request_target trigger, or a workflow that
//   has one calls it), actions/cache/save, a Blacksmith sticky disk that commits and any cache credential (a secret named
//   like CACHE, SCCACHE or STICKY, in the step, the job or the workflow env) need a condition only a trusted event
//   passes, unless the saved key names the pull request (github.event.pull_request.number). A trusted condition is a
//   chain of && whose links include github.event_name == 'push', 'schedule' or 'workflow_dispatch' (or != 'pull_request'
//   in a workflow without pull_request_target), with no || and no negated group.
// - actions/cache's own save stays allowed in pull request jobs: GitHub and Blacksmith scope it to the pull request's
//   ref, which only that pull request restores.
// - A composite action can be called from anywhere, so it saves or commits a disk only under github.event_name ==
//   'push', 'schedule' or 'workflow_dispatch'.
// - A pull_request_target or workflow_run workflow uses no cache or sticky disk and checks out no pull request code.
// - Release runs only from workflow_dispatch or workflow_call.
// - A cache save or sticky disk it can't read for sure (a flow mapping, an inline with:, a merge key, an alias for its
//   inputs) fails.
// Prints each breach and exits 1 if there is one.
import { existsSync, readdirSync, readFileSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const TRUSTED_EVENTS = new Set(["push", "schedule", "workflow_dispatch"]);
const CACHE_SECRET = /secrets\.[A-Za-z0-9_]*(CACHE|SCCACHE|STICKY)[A-Za-z0-9_]*/i;
const PR_KEY = /github\.event\.pull_request\.number/;
const PR_CODE_REF = /pull_request\.head|github\.head_ref|workflow_run\.head_(sha|branch)|refs\/pull\//;

const indentOf = (line) => line.length - line.trimStart().length;
const unquote = (text) => {
  const value = text.trim();
  if (value.length >= 2 && ((value[0] === '"' && value.at(-1) === '"') || (value[0] === "'" && value.at(-1) === "'"))) {
    return value.slice(1, -1).replace(/''/g, "'");
  }
  return value;
};
const keyOf = (line) => {
  const match = line.trimStart().match(/^(-\s+)?("[^"]*"|'[^']*'|[A-Za-z0-9_.-]+)\s*:(\s|$)/);
  return match ? unquote(match[2]) : null;
};

function blockAfter(lines, at) {
  const base = indentOf(lines[at]);
  const block = [];
  for (let i = at + 1; i < lines.length; i++) {
    if (lines[i].trim() === "" || lines[i].trimStart().startsWith("#")) continue;
    if (indentOf(lines[i]) <= base) break;
    block.push(lines[i]);
  }
  return block;
}

function field(lines, key, indent) {
  const at = lines.findIndex((line) => indentOf(line) === indent && !line.trimStart().startsWith("- ") && keyOf(line) === key);
  if (at < 0) return null;
  const inline = lines[at].slice(lines[at].indexOf(":") + 1).trim();
  if (inline && !/^[>|][-+]?$/.test(inline)) return unquote(inline);
  return blockAfter(lines, at).map((line) => line.trim()).join(inline.startsWith("|") ? "\n" : " ");
}

function splitSteps(lines) {
  const steps = [];
  let indent = null;
  for (const line of lines) {
    const trimmed = line.trimStart();
    if (trimmed.startsWith("- ") && (indent === null || indentOf(line) === indent)) {
      indent = indentOf(line);
      steps.push([" ".repeat(indent + 2) + trimmed.slice(2)]);
    } else if (steps.length) steps[steps.length - 1].push(line);
  }
  return steps.map((step) => {
    const stepIndent = indentOf(step[0]);
    const text = step.join("\n");
    const flow = /^\s*\{/.test(step[0]);
    const withAt = step.findIndex((line) => indentOf(line) === stepIndent && keyOf(line) === "with");
    const withInline = withAt < 0 ? "" : step[withAt].slice(step[withAt].indexOf(":") + 1).trim();
    const withBlock = withAt < 0 ? [] : blockAfter(step, withAt);
    const flowUses = flow ? (text.match(/uses:\s*["']?([^,}\s"']+)/) || [])[1] || "" : "";
    let unreadable = "";
    if (flow) unreadable = "written as a flow mapping";
    else if (withInline) unreadable = withInline.startsWith("*") ? "given its inputs by an alias" : "given its with: inline";
    else if (/^\s*<<\s*:/m.test(text)) unreadable = "using a merge key (<<:)";
    return {
      text,
      unreadable,
      name: field(step, "name", stepIndent) || field(step, "uses", stepIndent) || flowUses || step[0].trim(),
      uses: field(step, "uses", stepIndent) || flowUses,
      if: field(step, "if", stepIndent) || "",
      input: (name) => field(withBlock, name, stepIndent + 2),
    };
  });
}

export function parseWorkflow(text, problems = [], where = "workflow") {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const top = (key) => lines.findIndex((line) => indentOf(line) === 0 && keyOf(line) === key);
  const triggers = new Set();
  const onAt = top("on");
  if (onAt >= 0) {
    const inline = lines[onAt].slice(lines[onAt].indexOf(":") + 1).trim();
    if (inline) for (const name of inline.replace(/[[\]]/g, "").split(",")) if (unquote(name)) triggers.add(unquote(name));
    const block = blockAfter(lines, onAt);
    const childIndent = block.length ? indentOf(block[0]) : 0;
    for (const line of block) {
      if (indentOf(line) !== childIndent) continue;
      const name = line.trimStart().startsWith("- ") ? unquote(line.trimStart().slice(2)) : keyOf(line);
      if (name) triggers.add(name);
    }
  }
  const envAt = top("env");
  const env = envAt < 0 ? "" : blockAfter(lines, envAt).join("\n");
  const jobsAt = top("jobs");
  const jobs = [];
  const anchors = {};
  if (jobsAt >= 0) {
    const body = blockAfter(lines, jobsAt);
    const jobIndent = body.length ? indentOf(body[0]) : 2;
    const starts = body.map((line, i) => (indentOf(line) === jobIndent && keyOf(line) ? i : -1)).filter((i) => i >= 0);
    for (const [n, start] of starts.entries()) {
      const block = body.slice(start + 1, n + 1 < starts.length ? starts[n + 1] : body.length);
      const inner = block.length ? indentOf(block[0]) : jobIndent + 2;
      const name = keyOf(body[start]);
      const job = { name, if: field(block, "if", inner) || "", env: "", uses: field(block, "uses", inner) || "", steps: [] };
      const jobEnvAt = block.findIndex((line) => indentOf(line) === inner && keyOf(line) === "env");
      if (jobEnvAt >= 0) job.env = [block[jobEnvAt], ...blockAfter(block, jobEnvAt)].join("\n");
      const stepsAt = block.findIndex((line) => indentOf(line) === inner && keyOf(line) === "steps");
      if (stepsAt >= 0) {
        const after = block[stepsAt].slice(block[stepsAt].indexOf(":") + 1).trim();
        const anchor = after.match(/^&([A-Za-z0-9_-]+)/);
        const alias = after.match(/^\*([A-Za-z0-9_-]+)/);
        if (alias) job.alias = alias[1];
        else if (after && !anchor) problems.push(`${where}: job ${name}'s steps can't be read`);
        else job.steps = splitSteps(blockAfter(block, stepsAt));
        if (anchor) anchors[anchor[1]] = job.steps;
      }
      jobs.push(job);
    }
    for (const job of jobs) {
      if (!job.alias) continue;
      if (!anchors[job.alias]) problems.push(`${where}: job ${job.name}'s steps alias *${job.alias}, which nothing defines`);
      job.steps = anchors[job.alias] || [];
    }
  }
  return { triggers, env, jobs };
}

export function parseAction(text) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const runsAt = lines.findIndex((line) => indentOf(line) === 0 && keyOf(line) === "runs");
  const runs = runsAt < 0 ? [] : blockAfter(lines, runsAt);
  const inner = runs.length ? indentOf(runs[0]) : 2;
  const stepsAt = runs.findIndex((line) => indentOf(line) === inner && keyOf(line) === "steps");
  return { steps: stepsAt < 0 ? [] : splitSteps(blockAfter(runs, stepsAt)) };
}

export function trusted(condition, { allowNotPullRequest = false } = {}) {
  const expression = condition.replace(/\$\{\{|\}\}/g, " ").replace(/\s+/g, " ").trim();
  if (!expression || expression.includes("||")) return false;
  if (/!\s*\(|!\s*github\.event_name|!\s*contains|!\s*startsWith/.test(expression)) return false;
  const links = expression.split("&&").map((link) => link.trim().replace(/^\(+|\)+$/g, "").trim());
  return links.some((link) => {
    const match = link.match(/^github\.event_name\s*(==|!=)\s*'([a-z_]+)'$/);
    if (!match) return false;
    if (match[1] === "==") return TRUSTED_EVENTS.has(match[2]);
    return allowNotPullRequest && match[2] === "pull_request";
  });
}

const isSave = (step) => /^actions\/cache\/save@/.test(step.uses);
const isCache = (step) => /^actions\/cache(\/restore|\/save)?@/.test(step.uses);
const isStickyDisk = (step) => /^useblacksmith\/stickydisk@/.test(step.uses);
const commitsDisk = (step) => !/^false$/i.test((step.input("commit") || "true").trim());

function prKeyed(step, job, workflowEnv) {
  const key = step.input("key") || "";
  if (PR_KEY.test(key)) return true;
  const names = [...key.matchAll(/env\.([A-Za-z0-9_]+)/g)].map(([, name]) => name);
  if (!names.length) return false;
  const definedByPr = (env, name) => new RegExp(`(^|\\n)\\s*${name}\\s*:[^\\n]*github\\.event\\.pull_request\\.number`).test(env);
  return names.some((name) => definedByPr(job.env, name) || definedByPr(workflowEnv, name));
}

export function checkWorkflow(path, text, { calledFromPullRequest = false } = {}) {
  const problems = [];
  const { triggers, env, jobs } = parseWorkflow(text, problems, path);
  const pullRequest = calledFromPullRequest || triggers.has("pull_request") || triggers.has("pull_request_target");
  const privileged = triggers.has("pull_request_target") || triggers.has("workflow_run");
  const allowNotPullRequest = !triggers.has("pull_request_target") && !calledFromPullRequest;
  if (/(^|\/)release\.ya?ml$/.test(path)) {
    const extra = [...triggers].filter((name) => !["workflow_dispatch", "workflow_call"].includes(name));
    if (extra.length) problems.push(`${path}: Release must run only from workflow_dispatch or workflow_call, not ${extra.join(", ")}`);
  }
  if (pullRequest && CACHE_SECRET.test(env)) problems.push(`${path}: a pull request run gets a cache credential in the workflow's env`);
  for (const job of jobs) {
    const jobTrusted = trusted(job.if, { allowNotPullRequest });
    if (pullRequest && !jobTrusted && CACHE_SECRET.test(job.env)) problems.push(`${path}: job ${job.name}: a pull request run gets a cache credential in the job's env`);
    for (const step of job.steps) {
      const where = `${path}: job ${job.name}, step ${step.name}`;
      if (privileged && (isCache(step) || isStickyDisk(step))) problems.push(`${where}: a pull_request_target or workflow_run workflow uses no cache or sticky disk`);
      if (privileged && /^actions\/checkout@/.test(step.uses) && PR_CODE_REF.test(step.input("ref") || "")) problems.push(`${where}: a pull_request_target or workflow_run workflow checks out no pull request code`);
      if (!pullRequest || jobTrusted || trusted(step.if, { allowNotPullRequest })) continue;
      if ((isSave(step) || isStickyDisk(step) || CACHE_SECRET.test(step.text)) && step.unreadable) {
        problems.push(`${where}: a pull request run can reach this cache step, ${step.unreadable}, which can't be checked; write it as a block`);
        continue;
      }
      if (isSave(step) && !prKeyed(step, job, env)) problems.push(`${where}: a pull request run can reach this cache save; gate it to push, schedule or workflow_dispatch, or key it by github.event.pull_request.number`);
      if (isStickyDisk(step) && commitsDisk(step)) problems.push(`${where}: a pull request run can commit this sticky disk; set commit: "false" for pull requests`);
      if (CACHE_SECRET.test(step.text)) problems.push(`${where}: a pull request run gets a cache credential`);
    }
  }
  return problems;
}

export function checkAction(path, text) {
  const problems = [];
  for (const step of parseAction(text).steps) {
    const where = `${path}: step ${step.name}`;
    if (trusted(step.if)) continue;
    if ((isSave(step) || isStickyDisk(step)) && step.unreadable) problems.push(`${where}: a cache step ${step.unreadable} can't be checked; write it as a block`);
    if (isSave(step)) problems.push(`${where}: a composite action can be called by a pull request, so it saves only under github.event_name == 'push', 'schedule' or 'workflow_dispatch'`);
    if (isStickyDisk(step) && commitsDisk(step)) problems.push(`${where}: a composite action commits a sticky disk only under a trusted event`);
    if (CACHE_SECRET.test(step.text)) problems.push(`${where}: a composite action takes a cache credential only under a trusted event`);
  }
  return problems;
}

export function checkRepo(root) {
  const problems = [];
  const workflows = join(root, ".github/workflows");
  const files = readdirSync(workflows).filter((name) => /\.ya?ml$/.test(name)).sort();
  const texts = Object.fromEntries(files.map((name) => [name, readFileSync(join(workflows, name), "utf8")]));
  const calledFromPullRequest = new Set();
  let grew = true;
  while (grew) {
    grew = false;
    for (const name of files) {
      const { triggers, jobs } = parseWorkflow(texts[name]);
      const pullRequest = calledFromPullRequest.has(name) || triggers.has("pull_request") || triggers.has("pull_request_target");
      if (!pullRequest) continue;
      for (const job of jobs) {
        const called = job.uses.match(/^\.\/\.github\/workflows\/([^@]+)$/);
        if (!called || trusted(job.if, { allowNotPullRequest: !triggers.has("pull_request_target") })) continue;
        if (!calledFromPullRequest.has(called[1])) {
          calledFromPullRequest.add(called[1]);
          grew = true;
        }
      }
    }
  }
  for (const name of files) {
    problems.push(...checkWorkflow(`.github/workflows/${name}`, texts[name], { calledFromPullRequest: calledFromPullRequest.has(name) }));
  }
  const actions = join(root, ".github/actions");
  if (existsSync(actions)) {
    for (const name of readdirSync(actions).sort()) {
      for (const file of ["action.yml", "action.yaml"]) {
        const path = join(actions, name, file);
        if (existsSync(path)) problems.push(...checkAction(relative(root, path), readFileSync(path, "utf8")));
      }
    }
  }
  return problems;
}

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  if (["-h", "--help"].includes(process.argv[2])) {
    const header = readFileSync(fileURLToPath(import.meta.url), "utf8").split("\n").slice(1);
    console.log(header.slice(0, header.findIndex((line) => !line.startsWith("//"))).map((line) => line.replace(/^\/\/ ?/, "")).join("\n"));
    process.exit(0);
  }
  const root = process.argv[2] || fileURLToPath(new URL("../../", import.meta.url));
  const problems = checkRepo(root);
  for (const problem of problems) console.error(problem);
  if (problems.length) process.exit(1);
  console.log("cache-trust: no pull request run can write a cache a trusted run restores");
}
