import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { mkdtemp, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const SERVER = fileURLToPath(new URL("../server.mjs", import.meta.url));
const PRELOAD = `data:text/javascript,${encodeURIComponent(`
import { createInterface } from "node:readline";
createInterface({ input: process.stdin }).on("line", (line) => {
  if (line === "listeners") process.stdout.write("LISTENERS:" + process.listenerCount("unhandledRejection") + "\\n");
  if (line === "error") void Promise.reject(new Error("boom Authorization: Bearer supersecret1234567890"));
  if (line === "null-proto") void Promise.reject(Object.create(null));
});
`)}`;

test("server.mjs registers an unhandledRejection guard and stays alive on unexpected rejections", { timeout: 15_000 }, async (t) => {
  const dir = await mkdtemp(join(tmpdir(), "ardia-feedback-server-"));
  t.after(() => rm(dir, { recursive: true, force: true }));

  const child = spawn(
    process.execPath,
    ["--import", PRELOAD, SERVER, "--local", dir, "--port", "0", "--host", "127.0.0.1"],
    { stdio: ["pipe", "pipe", "pipe"] },
  );

  let stdout = "";
  let stderr = "";
  const waiters = new Set();
  const notify = () => {
    for (const check of [...waiters]) check();
  };
  child.stdout.setEncoding("utf8");
  child.stderr.setEncoding("utf8");
  child.stdout.on("data", (chunk) => {
    stdout += chunk;
    notify();
  });
  child.stderr.on("data", (chunk) => {
    stderr += chunk;
    notify();
  });

  const closed = new Promise((resolve, reject) => {
    child.once("error", reject);
    child.once("close", (code, signal) => resolve({ code, signal }));
  });

  t.after(async () => {
    child.stdin.end();
    if (child.exitCode === null && child.signalCode === null) child.kill("SIGTERM");
    await closed.catch(() => {});
  });

  const awaitOutput = (stream, pattern, label) =>
    new Promise((resolve, reject) => {
      let settled = false;
      const done = (fn, value) => {
        if (settled) return;
        settled = true;
        waiters.delete(check);
        fn(value);
      };
      const check = () => {
        const match = pattern.exec(stream === "stdout" ? stdout : stderr);
        if (match) done(resolve, match);
      };
      waiters.add(check);
      closed.then(
        ({ code, signal }) => done(reject, new Error(`server closed before ${label} (code=${code}, signal=${signal})\nstderr:\n${stderr}`)),
        (error) => done(reject, error),
      );
      check();
    });

  const [, url] = await awaitOutput("stdout", /\[feedback\] local on (http:\/\/127\.0\.0\.1:\d+)/, "listening");
  assert.equal((await fetch(`${url}/healthz`)).status, 200);

  child.stdin.write("listeners\n");
  const [, count] = await awaitOutput("stdout", /LISTENERS:(\d+)/, "listener count");
  assert.ok(Number(count) >= 1, `expected unhandledRejection listener, got ${count}`);

  child.stdin.write("error\n");
  await awaitOutput("stderr", /\[feedback\] unhandled rejection:.*boom/, "error rejection log");
  assert.ok(!stderr.includes("supersecret1234567890"), `secret leaked to stderr:\n${stderr}`);
  assert.equal(child.exitCode, null);
  assert.equal((await fetch(`${url}/healthz`)).status, 200);

  child.stdin.write("null-proto\n");
  await awaitOutput("stderr", /\[feedback\] unhandled rejection: unknown/, "null-proto rejection log");
  assert.equal(child.exitCode, null);
  assert.equal((await fetch(`${url}/healthz`)).status, 200);

  child.stdin.end();
  child.kill("SIGTERM");
  const exit = await closed;
  if (process.platform !== "win32") assert.equal(exit.code, 0, stderr);
});
