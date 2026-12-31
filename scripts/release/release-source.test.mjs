import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { workflows } from "../ci/workflows.mjs";
import "../lib/scratch-git.mjs";
import { testFolder } from "../lib/test-folder.mjs";

const script = fileURLToPath(new URL("release-source.sh", import.meta.url));
const dir = testFolder("release-source-");
const repo = join(dir, "repo");
mkdirSync(repo);
const git = (cwd, ...args) => {
  const result = spawnSync("git", ["-c", "user.name=release", "-c", "user.email=release@example.invalid", ...args], { cwd, encoding: "utf8" });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim();
};
const commit = (files) => {
  for (const [path, text] of Object.entries(files)) {
    if (text === null) {
      rmSync(join(repo, path));
      continue;
    }
    mkdirSync(dirname(join(repo, path)), { recursive: true });
    writeFileSync(join(repo, path), text, { mode: 0o755 });
  }
  git(repo, "add", "-A");
  git(repo, "commit", "-q", "--allow-empty", "-m", "change");
  return git(repo, "rev-parse", "HEAD");
};
const calls = (...paths) => paths.map((path) => `      - run: ${path}\n`).join("");

git(repo, "init", "-q", "-b", "main");
mkdirSync(join(repo, "scripts/release"), { recursive: true });
copyFileSync(script, join(repo, "scripts/release/release-source.sh"));
const first = commit({
  "scripts/release/promote-source.sh": '#!/usr/bin/env bash\necho "tag_sha=$PROMOTED" > "$1"\n',
  "scripts/build.sh": "",
  ".github/workflows/release.yml": calls("scripts/release/release-source.sh", "scripts/build.sh"),
  ".github/workflows/_os-macos.yml": calls("scripts/build.sh"),
  ".github/workflows/_os-linux.yml": calls("scripts/build.sh"),
  ".github/workflows/_os-windows.yml": calls("scripts/build.sh"),
});
const green = commit({});
const tip = commit({ "README.md": "newer" });
git(repo, "tag", "-m", "annotated", "marked", green);
git(repo, "checkout", "-q", "-b", "side", green);
const unmerged = commit({ "side.md": "not merged" });
git(repo, "checkout", "-q", "main");

let count = 0;
const pick = (env = {}) => {
  const out = join(dir, `out-${count++}`);
  const result = spawnSync("bash", [script, out], { cwd: repo, encoding: "utf8", env: { ...process.env, GITHUB_STEP_SUMMARY: "", COMMIT: "", FROM_RUN: "", GITHUB_SHA: tip, ...env } });
  return { ...result, out: existsSync(out) ? readFileSync(out, "utf8") : "" };
};
const refused = (env, pattern) => {
  const result = pick(env);
  assert.equal(result.status, 1, result.stdout + result.stderr);
  assert.match(result.stdout, pattern);
  assert.doesNotMatch(result.out, /source_sha=/);
};

test("a release builds main's dispatched commit unless it names an older one", () => {
  assert.equal(pick().out, `source_sha=${tip}\n`);
  assert.equal(pick({ COMMIT: green }).out, `source_sha=${green}\n`);
  assert.equal(pick({ COMMIT: tip }).out, `source_sha=${tip}\n`);
});

test("commit takes only a full lowercase SHA", () => {
  for (const COMMIT of ["main", "HEAD~1", "refs/heads/main", green.slice(0, 12), "A".repeat(40), `${green}0`, ` ${green}`, `${green}\n`, `${green}\n${tip}`, "--all", `$(touch ${join(dir, "ran")})`, "g".repeat(40)])
    refused({ COMMIT }, /^::error::commit must be a full 40-character lowercase commit SHA\n$/);
  assert.equal(existsSync(join(dir, "ran")), false);
});

test("commit must already be on main at or before the dispatched commit", () => {
  refused({ COMMIT: unmerged }, /isn't on main/);
  refused({ COMMIT: "0".repeat(40) }, /isn't on main/);
  refused({ COMMIT: tip, GITHUB_SHA: green }, /isn't on main/);
  refused({ COMMIT: git(repo, "rev-parse", "marked") }, /isn't on main/);
  refused({ COMMIT: git(repo, "rev-parse", `${green}^{tree}`) }, /isn't on main/);
});

test("commit and from_run can't be combined, and from_run releases the commit its dry run built", () => {
  refused({ COMMIT: green, FROM_RUN: "42", PROMOTED: green }, /can't be combined/);
  assert.equal(pick({ FROM_RUN: "42", PROMOTED: green }).out, `tag_sha=${green}\nsource_sha=${green}\n`);
});

test("a commit without a file the newer workflows call is refused, and other workflow changes only warn", () => {
  const added = commit({ "scripts/new.sh": "", ".github/workflows/_os-linux.yml": calls("scripts/build.sh", "scripts/new.sh", "scripts/typo.sh") });
  refused({ COMMIT: green, GITHUB_SHA: added }, /call files [0-9a-f]{40} doesn't have: scripts\/new\.sh\. Release a newer commit/);
  assert.equal(pick({ FROM_RUN: "42", PROMOTED: green, GITHUB_SHA: added }).status, 0, "a promotion runs no platform build");
  const later = commit({ "README.md": "later" });
  assert.equal(pick({ COMMIT: added, GITHUB_SHA: later }).stdout, `Releasing ${added}\n`);
  const reworded = commit({ ".github/workflows/_os-linux.yml": `${calls("scripts/build.sh")}\n` });
  const warned = pick({ COMMIT: added, GITHUB_SHA: reworded });
  assert.equal(warned.status, 0, warned.stdout + warned.stderr);
  assert.match(warned.stdout, /^::warning::.*_os-linux\.yml$/m);
  const publish = commit({ "scripts/tag.sh": "", ".github/workflows/release.yml": calls("scripts/release/release-source.sh", "scripts/tag.sh") });
  refused({ FROM_RUN: "42", PROMOTED: green, GITHUB_SHA: publish }, /scripts\/tag\.sh/);
});

test("a commit from before release-source.sh existed can still be promoted", () => {
  const before = commit({ "scripts/release/release-source.sh": null });
  const head = commit({ "scripts/release/release-source.sh": "" });
  assert.equal(pick({ FROM_RUN: "42", PROMOTED: before, GITHUB_SHA: head }).status, 0);
});

test("the site's downloads land on main's newest commit when the release built an older one", () => {
  const { run } = workflows.release.jobs.publish.steps.find((step) => step.name === "Update Nix pins and site downloads");
  const [origin, work, bin] = ["origin", "work", "bin"].map((name) => join(dir, name));
  git(dir, "clone", "-q", "--bare", repo, origin);
  git(dir, "clone", "-q", origin, work);
  git(work, "config", "user.name", "release");
  git(work, "config", "user.email", "release@example.invalid");
  for (const path of ["packaging/nix/nightly.json", "apps/site/src/data/release.json"]) {
    mkdirSync(dirname(join(work, path)), { recursive: true });
    writeFileSync(join(work, path), "old\n");
  }
  git(work, "add", "-A");
  git(work, "commit", "-qm", "pins");
  const released = git(work, "rev-parse", "HEAD");
  writeFileSync(join(work, "newer.md"), "merged during the release\n");
  git(work, "add", "-A");
  git(work, "commit", "-qm", "newer");
  git(work, "push", "-q", "origin", "HEAD:main");
  const newest = git(work, "rev-parse", "HEAD");
  git(work, "checkout", "-q", "--detach", released);
  mkdirSync(bin);
  writeFileSync(join(bin, "node"), "#!/bin/bash\necho new > packaging/nix/nightly.json\n", { mode: 0o755 });
  writeFileSync(join(bin, "gh"), "#!/bin/bash\n", { mode: 0o755 });
  const result = spawnSync("bash", ["-eo", "pipefail", "-c", run], { cwd: work, encoding: "utf8", env: { ...process.env, PATH: `${bin}:${process.env.PATH}`, VERSION: "1.2.3-nightly.1" } });
  assert.equal(result.status, 0, result.stdout + result.stderr);
  assert.equal(git(origin, "rev-parse", "main^"), newest);
  assert.equal(git(origin, "show", "main:packaging/nix/nightly.json"), "new");
});
