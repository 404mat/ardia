import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import test from "node:test";

test("the bot logs unhandled rejections without leaking their contents and stays alive", () => {
  const script = `
    import { Client } from "discord.js";
    Client.prototype.login = () => new Promise(() => {});
    await import("./index.ts");
    void Promise.reject(new Error("private message"));
    void Promise.reject(Object.create(null));
    setImmediate(() => process.exit(0));
  `;
  const env: NodeJS.ProcessEnv = {
    DISCORD_BOT_TOKEN: "test",
    ...(process.env.PATH ? { PATH: process.env.PATH } : {}),
    ...(process.env.HOME ? { HOME: process.env.HOME } : {}),
    ...(process.env.TMPDIR ? { TMPDIR: process.env.TMPDIR } : {}),
    ...(process.env.TEMP ? { TEMP: process.env.TEMP } : {}),
    ...(process.env.TMP ? { TMP: process.env.TMP } : {}),
    ...(process.env.SystemRoot ? { SystemRoot: process.env.SystemRoot } : {}),
  };
  const child = spawnSync(
    process.execPath,
    ["--import", "tsx", "--input-type=module", "--eval", script],
    {
      cwd: import.meta.dirname,
      env,
      encoding: "utf8",
      timeout: 15_000,
    },
  );
  assert.ifError(child.error);
  assert.equal(child.signal, null, child.stderr);
  assert.equal(child.status, 0, child.stderr);
  const rejectionLines = child.stderr
    .split(/\r?\n/)
    .filter((line) => line === "[bot] unhandled rejection");
  assert.equal(rejectionLines.length, 2, child.stderr);
  assert.doesNotMatch(child.stderr, /private message/);
  assert.doesNotMatch(child.stdout, /private message/);
});
