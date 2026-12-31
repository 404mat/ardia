import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";
import { testFolder } from "../lib/test-folder.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const run = (library, body, env = {}) =>
  spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(join(here, library))}; ${body}`], { encoding: "utf8", env: { ...process.env, ...env } });

test("a profile grants browser passkeys only when a whole line says true, however much follows it", () => {
  const dir = testFolder("release-lib-");
  const bin = join(dir, "bin");
  const said = join(dir, "said");
  mkdirSync(bin);
  writeFileSync(join(bin, "security"), "#!/bin/sh\nexit 0\n", { mode: 0o755 });
  writeFileSync(join(bin, "plutil"), `#!/bin/sh\ncat ${JSON.stringify(said)}\n`, { mode: 0o755 });
  for (const [output, status] of [["true\n", 0], [`true\n${"filler\n".repeat(30_000)}`, 0], ["false\n", 1], ["untrue\n", 1], ["", 1]]) {
    writeFileSync(said, output);
    const result = run("lib.sh", "grants_browser_passkeys profile", { PATH: `${bin}:${process.env.PATH}` });
    assert.deepEqual([result.status, result.stdout], [status, ""], output.slice(0, 20));
  }
});

test("the publish lock's time is read from a message larger than a pipe holds", () => {
  const held = (message) =>
    run("publish-lock.sh", `
new_lock_commit() { echo ours; }
lock_push() { return 1; }
lock_remote_sha() { echo 0123456789abcdef; }
lock_message() { ${message}; }
take_lock test 0 0`, { PUBLISH_LOCK: "" });
  const long = held(`echo "publish lock: a by b since $(date -u +%s)"; awk 'BEGIN { for (n = 0; n < 14000; n++) print "publish lock: a by b since 1700000000" }'`);
  assert.equal(long.status, 1);
  assert.match(long.stderr, /error: publishing is locked by publish lock: a by b since/);
  assert.match(long.stderr, /can't be broken\)/);
  const unread = held("echo unrelated");
  assert.equal(unread.status, 1);
  assert.match(unread.stderr, /its holder and time can't be read/);
});
