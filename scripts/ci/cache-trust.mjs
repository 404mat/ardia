#!/usr/bin/env node
// Checks that pull request runs can't write a cache that main, a release or another branch restores.
//
//   scripts/ci/cache-trust.mjs [repo root]
//
// Rules, for every workflow in .github/workflows and composite action in .github/actions:
// - In a job a pull request can run, actions/cache/save, a committing Blacksmith sticky disk and any cache credential
//   (a secret named like CACHE, SCCACHE or STICKY) need a condition that only a trusted event passes (push, schedule,
//   workflow_dispatch), unless the saved key names the pull request (github.event.pull_request.number).
//   actions/cache's own save stays allowed: GitHub and Blacksmith scope it to the pull request's ref, which only that
//   pull request restores.
// - A composite action can't tell who calls it, so it never saves with actions/cache/save or commits a sticky disk.
// - A pull_request_target or workflow_run workflow uses no cache or sticky disk at all, and checks out no pull
//   request code.
// - Release runs only from workflow_dispatch or workflow_call, so it restores only caches its trusted refs wrote.
// Prints each breach and exits 1 if there is one.
import { readdirSync, readFileSync, existsSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const TRUSTED_EVENT = /github\.event_name\s*==\s*'(push|schedule|workflow_dispatch)'|github\.event_name\s*!=\s*'pull_request'/;
const PULL_REQUEST_ESCAPE = /github\.head_ref|github\.event\.pull_request|\|\|\s*github\.event_name\s*==\s*'pull_request'/;
const CACHE_SECRET = /secrets\.[A-Z0-9_]*(CACHE|SCCACHE|STICKY)[A-Z0-9_]*/;
const PR_KEY = /github\.event\.pull_request\.number/;
const PR_CODE_REF = /pull_request\.head|github\.head_ref|workflow_run\.head_(sha|branch)/;

const indentOf = (line) => line.length - line.trimStart().length;

function blockAfter(lines, at) {
  const base = indentOf(lines[at]);
  const block = [];
  for (let i = at + 1; i < lines.length; i++) {
    if (lines[i].trim() === "" || lines[i].trimStart().startsWith("#")) { block.push(lines[i]); continue; }
    if (indentOf(lines[i]) <= base) break;
    block.push(lines[i]);
  }
  return block;
}

function keyValue(lines, key, indent) {
  const prefix = `${" ".repeat(indent)}${key}:`;
  const at = lines.findIndex((line) => line.startsWith(prefix) && indentOf(line) === indent);
  if (at < 0) return null;
  const inline = lines[at].slice(prefix.length).trim();
  if (inline && !/^[>|][-+]?$/.test(inline)) return inline;
  return blockAfter(lines, at).map((line) => line.trim()).join(" ");
}

function splitSteps(lines) {
  const steps = [];
  let indent = null;
  for (const line of lines) {
    const trimmed = line.trimStart();
    if (trimmed.startsWith("- ") && (indent === null || indentOf(line) === indent)) {
      indent = indentOf(line);
      steps.push([" ".repeat(indent + 2) + trimmed.slice(2)]);
    } else if (steps.length && line.trim() !== "") steps[steps.length - 1].push(line);
  }
  return steps.map((step) => {
    const stepIndent = indentOf(step[0]);
    const field = (name) => keyValue(step, name, stepIndent);
    const withAt = step.findIndex((line) => line.startsWith(`${" ".repeat(stepIndent)}with:`));
    const withBlock = withAt < 0 ? [] : blockAfter(step, withAt);
    const input = (name) => keyValue(withBlock, name, stepIndent + 2);
    return { text: step.join("\n"), uses: field("uses") || "", if: field("if") || "", input };
  });
}

export function parseWorkflow(text) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const onAt = lines.findIndex((line) => /^"?on"?:/.test(line));
  const triggers = new Set();
  if (onAt >= 0) {
    const inline = lines[onAt].replace(/^"?on"?:/, "").trim();
    if (inline) for (const name of inline.replace(/[[\]]/g, "").split(",")) triggers.add(name.trim());
    for (const line of blockAfter(lines, onAt)) if (indentOf(line) === 2 && /^\s+[a-z_]+:/.test(line)) triggers.add(line.trim().replace(/:.*$/, ""));
  }
  const jobsAt = lines.findIndex((line) => line === "jobs:");
  const jobs = [];
  const anchors = {};
  if (jobsAt >= 0) {
    const body = blockAfter(lines, jobsAt);
    const starts = body.map((line, i) => (indentOf(line) === 2 && /^\s+[A-Za-z0-9_-]+:\s*$/.test(line) ? i : -1)).filter((i) => i >= 0);
    for (const [n, start] of starts.entries()) {
      const block = body.slice(start + 1, n + 1 < starts.length ? starts[n + 1] : body.length);
      const stepsAt = block.findIndex((line) => /^ {4}steps:/.test(line));
      const stepsLine = stepsAt >= 0 ? block[stepsAt].trim() : "";
      const job = { name: body[start].trim().slice(0, -1), if: keyValue(block, "if", 4) || "", env: keyValue(block, "env", 4) || "", steps: [] };
      if (stepsAt >= 0) {
        const anchor = stepsLine.match(/&([A-Za-z0-9_-]+)/);
        const alias = stepsLine.match(/^steps:\s*\*([A-Za-z0-9_-]+)/);
        if (alias) job.alias = alias[1];
        else job.steps = splitSteps(blockAfter(block, stepsAt));
        if (anchor) anchors[anchor[1]] = job.steps;
      }
      jobs.push(job);
    }
    for (const job of jobs) if (job.alias) job.steps = anchors[job.alias] || [];
  }
  return { triggers, jobs };
}

export function parseAction(text) {
  const lines = text.replace(/\r\n/g, "\n").split("\n");
  const stepsAt = lines.findIndex((line) => /^ {2}steps:/.test(line));
  return { steps: stepsAt < 0 ? [] : splitSteps(blockAfter(lines, stepsAt)) };
}

const trusted = (...conditions) => conditions.some((c) => TRUSTED_EVENT.test(c) && !PULL_REQUEST_ESCAPE.test(c));
const isSave = (step) => /^actions\/cache\/save@/.test(step.uses);
const isCache = (step) => /^actions\/cache(\/restore|\/save)?@/.test(step.uses);
const isStickyDisk = (step) => /^useblacksmith\/stickydisk@/.test(step.uses);
const commitsDisk = (step) => !/^["']?false["']?$/.test((step.input("commit") || "true").trim());

function prKeyed(step, job) {
  const key = step.input("key") || "";
  if (PR_KEY.test(key)) return true;
  return [...key.matchAll(/env\.([A-Za-z0-9_]+)/g)].some(([, name]) => new RegExp(`${name}:[^\\n]*github\\.event\\.pull_request\\.number`).test(job.env));
}

export function checkWorkflow(path, text) {
  const { triggers, jobs } = parseWorkflow(text);
  const problems = [];
  const pullRequest = triggers.has("pull_request") || triggers.has("pull_request_target");
  const privileged = triggers.has("pull_request_target") || triggers.has("workflow_run");
  if (/(^|\/)release\.yml$/.test(path)) {
    const extra = [...triggers].filter((name) => !["workflow_dispatch", "workflow_call"].includes(name));
    if (extra.length) problems.push(`${path}: Release must run only from workflow_dispatch or workflow_call, not ${extra.join(", ")}`);
  }
  for (const job of jobs) {
    for (const step of job.steps) {
      const where = `${path}: job ${job.name}, step ${step.text.split("\n")[0].trim()}`;
      if (privileged && (isCache(step) || isStickyDisk(step))) problems.push(`${where}: a pull_request_target or workflow_run workflow uses no cache or sticky disk`);
      if (privileged && /^actions\/checkout@/.test(step.uses) && PR_CODE_REF.test(step.input("ref") || "")) problems.push(`${where}: a pull_request_target or workflow_run workflow checks out no pull request code`);
      if (!pullRequest || trusted(job.if, step.if)) continue;
      if (isSave(step) && !prKeyed(step, job)) problems.push(`${where}: a pull request run can reach this cache save; gate it to push, schedule or workflow_dispatch, or key it by github.event.pull_request.number`);
      if (isStickyDisk(step) && commitsDisk(step)) problems.push(`${where}: a pull request run can commit this sticky disk; set commit: "false" for pull requests`);
      if (CACHE_SECRET.test(step.text)) problems.push(`${where}: a pull request run gets a cache credential`);
    }
    if (pullRequest && !trusted(job.if) && CACHE_SECRET.test(job.env)) problems.push(`${path}: job ${job.name}: a pull request run gets a cache credential in the job's env`);
  }
  return problems;
}

export function checkAction(path, text) {
  const problems = [];
  for (const step of parseAction(text).steps) {
    const where = `${path}: step ${step.text.split("\n")[0].trim()}`;
    if (trusted(step.if)) continue;
    if (isSave(step)) problems.push(`${where}: a composite action can't tell a pull request caller from a trusted one, so it never uses actions/cache/save`);
    if (isStickyDisk(step) && commitsDisk(step)) problems.push(`${where}: a composite action never commits a sticky disk`);
    if (CACHE_SECRET.test(step.text)) problems.push(`${where}: a composite action takes no cache credential`);
  }
  return problems;
}

export function checkRepo(root) {
  const problems = [];
  const workflows = join(root, ".github/workflows");
  for (const name of readdirSync(workflows).filter((n) => /\.ya?ml$/.test(n)).sort()) {
    problems.push(...checkWorkflow(`.github/workflows/${name}`, readFileSync(join(workflows, name), "utf8")));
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
