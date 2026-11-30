import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const WORKFLOWS = join(REPO, ".github/workflows");
const ENGINE = ["engine-ci.yml", "engine-seed.yml", "engine-seed-mac.yml", "engine-seed-tree.yml", "engine-store.yml"];

function read(name) {
  return readFileSync(join(WORKFLOWS, name), "utf8").replace(/\r\n/g, "\n");
}

function jobs(text) {
  const body = text.slice(text.indexOf("\njobs:\n") + 7);
  const out = new Map();
  let current = null;
  for (const line of body.split("\n")) {
    const header = line.match(/^  ([A-Za-z0-9_-]+):\s*$/);
    if (header) {
      current = header[1];
      out.set(current, []);
    } else if (current) {
      out.get(current).push(line);
    }
  }
  return new Map([...out].map(([name, lines]) => [name, lines.join("\n")]));
}

function jobIf(job) {
  const lines = job.split("\n");
  const start = lines.findIndex((line) => /^    if: /.test(line));
  if (start < 0) return "";
  const parts = [lines[start].replace(/^    if: /, "")];
  for (const line of lines.slice(start + 1)) {
    if (!/^      /.test(line)) break;
    parts.push(line.trim());
  }
  return parts.join(" ");
}

function triggeredByPullRequests(text) {
  const on = text.slice(text.indexOf("\non:"), text.indexOf("\njobs:"));
  return /\n  pull_request(_target)?:/.test(on) || /\n  pull_request(_target)?\s*$/m.test(on);
}

function trustedOnly(condition) {
  return /github\.ref == 'refs\/heads\/main'/.test(condition) || /github\.event_name != 'pull_request'/.test(condition);
}

const WRITE_CREDENTIALS = [
  [/\$\{\{\s*secrets\./, "a secret"],
  [/^\s+environment:/m, "a deployment environment"],
  [/^\s+(contents|actions|packages|id-token|pull-requests|issues|statuses): write/m, "a write permission"],
  [/commit: (?!"false")/, "a sticky disk it can commit"],
  [/uses: actions\/cache\/save@/, "a cache save outside its own namespace"],
  [/name: "\$\{\{ steps\.(pack|prefix)\.outputs/, "a Mac tree artifact"],
];

test("no engine workflow runs on pull_request_target", () => {
  for (const name of readdirSync(WORKFLOWS).filter((n) => n.endsWith(".yml"))) {
    if (!name.startsWith("engine")) continue;
    assert.doesNotMatch(read(name), /pull_request_target/, `${name} uses pull_request_target`);
  }
});

test("a job that can run for a pull request holds no write credential for anything main or a release reads", () => {
  let checked = 0;
  for (const name of ENGINE) {
    const text = read(name);
    if (!triggeredByPullRequests(text)) continue;
    for (const [job, body] of jobs(text)) {
      if (trustedOnly(jobIf(body))) continue;
      checked++;
      for (const [pattern, what] of WRITE_CREDENTIALS) {
        if (pattern.source.startsWith("uses: actions\\/cache\\/save") && /key: engine-overlay-\$\{\{ env\.BRANCH_KEY \}\}/.test(body)) {
          const saves = body.match(/uses: actions\/cache\/save@[^\n]*\n(?:\s+with:\n)?(?:\s+[a-z-]+: [^\n]*\n)+/g) || [];
          for (const save of saves) {
            assert.match(save, /key: engine-overlay-\$\{\{ env\.BRANCH_KEY \}\}/, `${name} ${job} saves a cache outside its branch's overlay`);
          }
          continue;
        }
        assert.doesNotMatch(body, pattern, `${name} ${job} can run for a pull request and holds ${what}`);
      }
    }
  }
  assert.ok(checked >= 3, "the scan finds Engine CI's pull request jobs");
});

test("the trusted half of a workflow_run never checks out the pull request's code", () => {
  const text = read("engine-store.yml");
  assert.match(text, /workflow_run:/);
  assert.match(text, /ref: \$\{\{ github\.event\.repository\.default_branch \}\}/);
  assert.doesNotMatch(text, /head_sha \}\}\n\s+persist-credentials|ref: \$\{\{ github\.event\.workflow_run\.head/);
});

test("the Mac tree is fetched only from trusted runs", () => {
  const store = readFileSync(join(REPO, "scripts/engine/ci/artifact_store.py"), "utf8");
  assert.match(store, /TRUSTED_EVENTS = \{"push", "workflow_dispatch", "schedule"\}/);
  assert.match(store, /head == \(run\.get\("repository"\) or \{\}\)\.get\("id"\)/);
});
