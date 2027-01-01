import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";

const HELPER = "scripts/lib/pwsh.mjs";
const OWN_FILE = "tools/checks/invariants/tests-start-pwsh-through-the-helper.mjs";
const WINDOWS_ONLY = "scripts/dev/agent/film-flow-windows.mjs";
const STARTS = /\b(?:spawn|spawnSync|exec|execSync|execFile|execFileSync)\(\s*(["'`])(?:[^"'`\s]*\/)?pwsh(?:\.exe)?(?:\1|\s)/g;
const starts = (path, source) => [...source.matchAll(STARTS)].map(({ index }) => `${path}:${source.slice(0, index).split("\n").length}`);

test("Node starts pwsh only through the helper, since starts that share a startup profile crash now and then (#20370)", () => {
  for (const bad of ['spawnSync("pwsh", ["-v"])', "spawn('pwsh', args)", 'execFileSync(\n  "pwsh",\n  args)', 'execSync("pwsh -NoProfile -File a.ps1")', "spawnSync(`/usr/bin/pwsh`, args)", 'spawn("pwsh.exe", args)'])
    assert.equal(starts("a.test.mjs", bad).length, 1, bad);
  for (const good of ['spawnPwsh(["-v"])', 'pwshOutput(["-NoProfile"])', 'spawnSync("powershell", args)', 'slow({ shell: "pwsh" })', 'spawnSync("bash", ["pwsh"])'])
    assert.deepEqual(starts("a.test.mjs", good), [], good);
  const files = execFileSync("git", ["ls-files", "-z", "--", "*.mjs", "*.cjs", "*.js", "*.ts"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 26 }).split("\0").filter(Boolean);
  for (const path of [HELPER, WINDOWS_ONLY]) {
    assert.ok(files.includes(path), path);
    assert.ok(starts(path, read(path)).length, `${path} no longer starts pwsh itself: drop it from this check`);
  }
  const others = files.filter((path) => ![HELPER, WINDOWS_ONLY, OWN_FILE].includes(path));
  assert.deepEqual(others.flatMap((path) => starts(path, read(path))), [], `use runPwsh, pwshOutput or spawnPwsh from ${HELPER}`);
});
