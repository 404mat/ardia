import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, chmodSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const lib = join(dirname(fileURLToPath(import.meta.url)), "engine-checks.sh");
const onMac = process.platform === "darwin";
const dir = mkdtempSync(join(tmpdir(), "engine-checks-"));
const KEY = "a".repeat(40);
const OTHER_KEY = "b".repeat(40);

function framework(name, version) {
  const resources = join(dir, name, "Versions", "C", "Resources");
  mkdirSync(resources, { recursive: true });
  spawnSync("ln", ["-sfn", "C", join(dir, name, "Versions", "Current")]);
  writeFileSync(join(resources, "Info.plist"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleShortVersionString</key><string>${version}</string></dict></plist>`);
  return join(dir, name);
}

function portTree() {
  const tree = join(dir, "port");
  mkdirSync(join(tree, "engine", "patches", "build"), { recursive: true });
  writeFileSync(join(tree, "engine", "engine-key.sh"), `#!/usr/bin/env bash\necho ${KEY}\n`);
  chmodSync(join(tree, "engine", "engine-key.sh"), 0o755);
  writeFileSync(join(tree, "engine", "patches", "build", "env.sh"), "export CHROMIUM_VERSION=158.0.8127.88\n");
  const git = (...args) => spawnSync("git", ["-C", tree, ...args], { encoding: "utf8" });
  git("init", "-q");
  git("add", ".");
  git("-c", "user.name=t", "-c", "user.email=t@t", "commit", "-qm", "port");
  return { tree, head: git("rev-parse", "HEAD").stdout.trim() };
}

const run = (body) => spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(lib)}; ${body}`], { encoding: "utf8" });

function provenance(name, lines) {
  const path = join(dir, name);
  writeFileSync(path, `version 0.2.50-nightly.1, build 150, nightly\n${lines.join("\n")}\n`);
  return path;
}

test("a framework version that isn't a Chromium version is refused", { skip: !onMac && "needs plutil" }, () => {
  for (const version of ["999", "158.0", "158.0.8127.88; true", ""]) {
    const result = run(`chromium_version_of ${JSON.stringify(framework(`bad-${version.length}`, version))}`);
    assert.notEqual(result.status, 0, `${version}: ${result.stdout}`);
    assert.match(result.stderr, /isn't a Chromium version|can't read/);
  }
  const good = run(`chromium_version_of ${JSON.stringify(framework("good", "158.0.8127.88"))}`);
  assert.equal(good.status, 0, good.stderr);
  assert.equal(good.stdout.trim(), "158.0.8127.88");
});

test("the framework's Chromium must be the one the port commit names", () => {
  const { tree } = portTree();
  assert.equal(run(`port_chromium_matches ${JSON.stringify(tree)} 158.0.8127.88`).status, 0);
  const other = run(`port_chromium_matches ${JSON.stringify(tree)} 159.0.1.1`);
  assert.notEqual(other.status, 0);
  assert.match(other.stderr, /names 158\.0\.8127\.88/);
});

test("the engine key comes from the port commit's tree, and a build naming another is refused", () => {
  const { tree, head } = portTree();
  const same = run(`port_build_matches ${JSON.stringify(tree)} ${JSON.stringify(provenance("same", [`engine key ${KEY}`, `gpui port ${head}`]))} 0`);
  assert.equal(same.status, 0, same.stderr);
  const forged = run(`port_build_matches ${JSON.stringify(tree)} ${JSON.stringify(provenance("forged", [`engine key ${OTHER_KEY}`, `gpui port ${head}`]))} 0`);
  assert.notEqual(forged.status, 0);
  assert.match(forged.stderr, /names engine key b{40}, but its port commit's engine key is a{40}/);
  const elsewhere = run(`port_build_matches ${JSON.stringify(tree)} ${JSON.stringify(provenance("elsewhere", [`engine key ${KEY}`, `gpui port ${"c".repeat(40)}`]))} 0`);
  assert.notEqual(elsewhere.status, 0);
  assert.match(elsewhere.stderr, /names port c{40}/);
  const unnamed = provenance("unnamed", [`engine key ${KEY}`]);
  assert.notEqual(run(`port_build_matches ${JSON.stringify(tree)} ${JSON.stringify(unnamed)} 0`).status, 0);
  assert.equal(run(`port_build_matches ${JSON.stringify(tree)} ${JSON.stringify(unnamed)} 1`).status, 0);
});
