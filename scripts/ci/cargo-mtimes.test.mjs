import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, statSync, utimesSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const SCRIPT = fileURLToPath(new URL("./cargo-mtimes.sh", import.meta.url));
const git = (cwd, ...args) => execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@t", ...args], { cwd, encoding: "utf8" });
const mtime = (path) => Math.floor(statSync(path).mtimeMs / 1000);

function checkout(files) {
  const repo = mkdtempSync(join(tmpdir(), "cargo-mtimes-"));
  git(repo, "init", "-q");
  for (const [name, text] of Object.entries(files)) {
    if (text === undefined) continue;
    mkdirSync(dirname(join(repo, name)), { recursive: true });
    writeFileSync(join(repo, name), text);
  }
  git(repo, "add", "-A");
  git(repo, "commit", "-qm", "files");
  return repo;
}

function run(repo, target) {
  return execFileSync("bash", [SCRIPT, target], { cwd: repo, encoding: "utf8" });
}

test("a file unchanged since the cached build gets back that build's mtime, and a changed or new one keeps the current time", () => {
  const target = mkdtempSync(join(tmpdir(), "cargo-mtimes-target-"));
  const first = checkout({ "a.rs": "fn a() {}\n", "b.rs": "fn b() {}\n" });
  try {
    assert.match(run(first, target), /0 files keep their cached mtime, 2 are new or changed, 0 are gone/);
    const cachedAt = 1700000000;
    for (const name of ["a.rs", "b.rs"]) utimesSync(join(first, name), cachedAt, cachedAt);
    const manifest = join(target, ".source-mtimes");
    writeFileSync(manifest, readFileSync(manifest, "utf8").replace(/^\d{12}\.\d{2}/gm, "202311142213.20"));

    const second = checkout({ "a.rs": "fn a() {}\n", "b.rs": "fn b() { changed() }\n", "c.rs": "fn c() {}\n" });
    try {
      const before = Math.floor(Date.now() / 1000) - 2;
      assert.match(run(second, target), /1 files keep their cached mtime, 2 are new or changed, 0 are gone/);
      assert.equal(mtime(join(second, "a.rs")), cachedAt, "the unchanged file looks as old as the cached build saw it");
      assert.ok(mtime(join(second, "b.rs")) >= before, "the changed file is newer than anything cached");
      assert.ok(mtime(join(second, "c.rs")) >= before, "a new file is newer than anything cached");
      const lines = readFileSync(manifest, "utf8").trim().split("\n");
      assert.equal(lines.length, 3, "the manifest describes this checkout for the next run");
      assert.ok(lines.some((line) => line.startsWith("202311142213.20\t") && line.endsWith("\ta.rs")));
    } finally {
      rmSync(second, { recursive: true, force: true });
    }
  } finally {
    rmSync(first, { recursive: true, force: true });
    rmSync(target, { recursive: true, force: true });
  }
});

test("the same content at another path doesn't count as unchanged", () => {
  const target = mkdtempSync(join(tmpdir(), "cargo-mtimes-target-"));
  const first = checkout({ "a.rs": "fn a() {}\n" });
  const second = checkout({ "moved.rs": "fn a() {}\n" });
  try {
    run(first, target);
    assert.match(run(second, target), /0 files keep their cached mtime, 1 are new or changed, 1 are gone/);
  } finally {
    for (const dir of [first, second, target]) rmSync(dir, { recursive: true, force: true });
  }
});

test("a folder gets the newest mtime under it, or the current time when a file in it is new, changed or gone, for build scripts that watch folders", () => {
  const target = mkdtempSync(join(tmpdir(), "cargo-mtimes-target-"));
  const files = { "kept/a.rs": "a\n", "kept/deep/b.rs": "b\n", "edited/c.rs": "c\n", "shrunk/d.rs": "d\n", "shrunk/e.rs": "e\n" };
  const first = checkout(files);
  try {
    run(first, target);
    const manifest = join(target, ".source-mtimes");
    writeFileSync(manifest, readFileSync(manifest, "utf8").replace(/^\d{12}\.\d{2}/gm, "202311142213.20"));
    const second = checkout({ ...files, "edited/c.rs": "c2\n", "shrunk/e.rs": undefined });
    try {
      const before = Math.floor(Date.now() / 1000) - 2;
      assert.match(run(second, target), /3 files keep their cached mtime, 1 are new or changed, 1 are gone/);
      assert.equal(mtime(join(second, "kept")), 1700000000);
      assert.equal(mtime(join(second, "kept/deep")), 1700000000);
      assert.ok(mtime(join(second, "edited")) >= before, "a folder holding a changed file is new");
      assert.ok(mtime(join(second, "shrunk")) >= before, "a folder that lost a file is new, though what's left is unchanged");
    } finally {
      rmSync(second, { recursive: true, force: true });
    }
  } finally {
    rmSync(first, { recursive: true, force: true });
    rmSync(target, { recursive: true, force: true });
  }
});

test("with no target dir it prints its usage and fails", () => {
  assert.throws(() => execFileSync("bash", [SCRIPT], { encoding: "utf8", stdio: "pipe" }), (error) => error.status !== 0 && /cargo-mtimes\.sh <target dir>/.test(error.stdout));
});
