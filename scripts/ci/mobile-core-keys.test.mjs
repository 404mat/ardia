import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import "../lib/scratch-git.mjs";
import { workflows } from "./workflows.mjs";

const HASHER = "scripts/ci/mobile-lock-hash.py";
const source = readFileSync(fileURLToPath(new URL("../../", import.meta.url)) + HASHER, "utf8");
const names = (list) => [...new RegExp(`^${list} = \\(([^)]*)\\)`, "m").exec(source)[1].matchAll(/"([^"]+)"/g)].map(([, name]) => name);
const ROOTS = names("MOBILE_ROOT_CRATES");
const DESKTOP = ["app", "test-features"];
const CORES = [
  { name: "iPhone simulator", job: workflows._mobile.jobs.ios, prefix: "mobile-core-xcframework-sim-mobile-ci-v3-", flag: "--ios-sources", files: names("IOS_CORE_FILES") },
  { name: "iPhone release", job: workflows["release-mobile"].jobs.release, prefix: "mobile-core-xcframework-ios-mobile-v2-", flag: "--ios-sources", files: names("IOS_CORE_FILES"), release: true },
  { name: "Android release", job: workflows["release-mobile"].jobs.android, prefix: "mobile-core-android-prebuilt-arm64-mobile-v2-", flag: "--android-sources", files: names("ANDROID_CORE_FILES"), release: true },
];
const bash = { skip: process.platform === "win32" && "drives bash scripts" };

function checkout(t, hasher = source) {
  const dir = mkdtempSync(join(tmpdir(), "mobile-core-keys-"));
  t.after(() => rmSync(dir, { recursive: true, force: true }));
  const git = (...args) => {
    const { status, stderr } = spawnSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", ...args], { cwd: dir, encoding: "utf8" });
    assert.equal(status, 0, stderr);
  };
  const write = (path, text) => {
    mkdirSync(dirname(join(dir, path)), { recursive: true });
    writeFileSync(join(dir, path), text);
  };
  const commit = (path, text) => {
    write(path, text);
    git("add", "-A");
    git("commit", "-qm", "edit");
  };
  for (const path of CORES.flatMap(({ files }) => files)) write(path, path);
  write("rust-toolchain.toml", '[toolchain]\nchannel = "1.100.0"\n');
  write("Cargo.toml", '[workspace]\nmembers = ["crates/*"]\n');
  write("Cargo.lock", ["version = 4", ...[...ROOTS, ...DESKTOP].map((name) => `[[package]]\nname = "${name}"\nversion = "0.3.0"`)].join("\n\n"));
  for (const name of [...ROOTS, ...DESKTOP]) write(`crates/${name}/Cargo.toml`, `[package]\nname = "${name}"\n`);
  if (hasher) write(HASHER, hasher);
  git("init", "-q");
  commit("README.md", "first");
  return { dir, write, commit };
}

function keyOf({ job, prefix }, dir) {
  const { key } = job.steps.find(({ id }) => id === "prebuilt").with;
  const ran = new Map([["xcode", "build=27B1"]]);
  const filled = key.replace(/\$\{\{ steps\.([\w-]+)\.outputs\.(\w+)[^}]*\}\}/g, (_, id, output) => {
    if (!ran.has(id)) {
      const out = join(dir, ".git", "step-output");
      writeFileSync(out, "");
      const { status, stderr } = spawnSync("bash", ["--norc", "-e", "-c", job.steps.find((step) => step.id === id).run], { cwd: dir, encoding: "utf8", env: { PATH: process.env.PATH, GITHUB_OUTPUT: out } });
      assert.equal(status, 0, stderr);
      ran.set(id, readFileSync(out, "utf8"));
    }
    return new RegExp(`^${output}=(.+)$`, "m").exec(ran.get(id))?.[1] ?? "";
  });
  assert.ok(filled.startsWith(prefix), filled);
  assert.doesNotMatch(filled, /\$\{\{/, "the key takes everything from steps this test runs");
  return filled;
}

for (const core of CORES) {
  test(`a desktop-only crate edit keeps the ${core.name} key, and every file its core is built from changes it`, bash, (t) => {
    const { dir, write } = checkout(t);
    const seen = new Set([keyOf(core, dir)]);
    for (const path of ["crates/app/src/main.rs", "crates/test-features/Cargo.toml", "apps/site/index.html"]) {
      write(path, '[package]\nname = "test-features"\nversion = "2"\n');
      assert.deepEqual([keyOf(core, dir)], [...seen], path);
    }
    for (const path of [...core.files, "crates/mobile/src/lib.rs", "crates/theme/new.json", "crates/uniffi-bindgen/src/main.rs"]) {
      write(path, path.endsWith("toml") ? '[toolchain]\nchannel = "1.101.0"\n' : "changed");
      const key = keyOf(core, dir);
      assert.ok(!seen.has(key), path);
      seen.add(key);
    }
  });
}

const withoutFlag = (flag) => {
  const older = source.split("\n").filter((line) => !line.includes(`add_argument("${flag}"`)).join("\n");
  assert.notEqual(older, source);
  return older;
};

for (const core of CORES.filter(({ release }) => release)) {
  test(`the ${core.name} key of a commit whose hasher has no ${core.flag} covers all of crates/`, bash, (t) => {
    const { dir, commit } = checkout(t, withoutFlag(core.flag));
    const seen = new Set([keyOf(core, dir)]);
    commit("README.md", "second");
    assert.deepEqual([keyOf(core, dir)], [...seen], "only build inputs count");
    for (const path of [...core.files, "crates/mobile/src/lib.rs", "crates/app/src/main.rs"]) {
      commit(path, path.endsWith("toml") ? '[toolchain]\nchannel = "1.101.0"\n' : "changed");
      const key = keyOf(core, dir);
      assert.ok(!seen.has(key), path);
      seen.add(key);
    }
  });

  test(`the ${core.name} job fails when a hasher that has ${core.flag} can't hash`, bash, (t) => {
    const { dir } = checkout(t, source.replace("def compute_sources_hash(", "def renamed("));
    assert.throws(() => keyOf(core, dir), /compute_sources_hash/);
  });
}

test("a commit with no hasher at all still gets an Android release core", bash, (t) => {
  const { dir } = checkout(t, null);
  const android = CORES.at(-1);
  const step = android.job.steps.find(({ id }) => id === "core-sources");
  const out = join(dir, ".git", "step-output");
  const { status, stderr } = spawnSync("bash", ["--norc", "-e", "-c", step.run], { cwd: dir, encoding: "utf8", env: { PATH: process.env.PATH, GITHUB_OUTPUT: out } });
  assert.equal(status, 0, stderr);
  assert.match(readFileSync(out, "utf8"), /^hash=[0-9a-f]{40}\n$/);
});
