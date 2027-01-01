import assert from "node:assert/strict";
import { mkdtempSync, readdirSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { test } from "node:test";
import { missingPwsh, noPwsh, pwshEnv, pwshOutput, runPwsh } from "./pwsh.mjs";

test("pwsh keeps no startup profile, which starts at the same time tear and then crash on (#20370)", { skip: noPwsh || (process.platform === "win32" && "XDG_CACHE_HOME moves the cache only off Windows") }, (t) => {
  const cache = mkdtempSync(join(tmpdir(), "pwsh-cache-"));
  t.after(() => rmSync(cache, { recursive: true, force: true }));
  const env = { ...process.env, XDG_CACHE_HOME: cache };
  assert.equal(pwshOutput(["-NoProfile", "-Command", "Write-Output $env:XDG_CACHE_HOME"], { env }).trim(), cache);
  assert.deepEqual(readdirSync(cache, { recursive: true }).filter((name) => name.includes("StartupProfileData")), []);
});

test("a failed pwsh says its status and both outputs, instead of handing its crash text to a parser", { skip: noPwsh }, () => {
  assert.throws(
    () => pwshOutput(["-NoProfile", "-Command", "Write-Output 'half a result'; [Console]::Error.WriteLine('the reason'); exit 3"]),
    ({ message }) => /ended with status 3\b/.test(message) && /half a result/.test(message) && /the reason/.test(message),
  );
});

test("a pwsh stopped at its timeout still says what it printed, and keeps the error as the cause", { skip: process.platform === "win32" && "stands in a shell script for pwsh" }, (t) => {
  const bin = mkdtempSync(join(tmpdir(), "pwsh-stand-in-"));
  t.after(() => rmSync(bin, { recursive: true, force: true }));
  writeFileSync(join(bin, "pwsh"), "#!/bin/sh\necho 'half a result'\necho 'the reason' >&2\nexec sleep 60\n", { mode: 0o755 });
  assert.throws(
    () => runPwsh([], { env: { ...process.env, PATH: `${bin}:${process.env.PATH}` }, timeout: 3_000 }),
    ({ message, cause }) => cause?.code === "ETIMEDOUT" && message.includes(cause.message) && /SIGTERM/.test(message) && /half a result/.test(message) && /the reason/.test(message),
  );
});

test("only a pwsh that isn't there skips a test, and one that can't start fails it", { skip: process.platform === "win32" && "Windows has no executable bit" }, (t) => {
  const bin = mkdtempSync(join(tmpdir(), "pwsh-broken-"));
  t.after(() => rmSync(bin, { recursive: true, force: true }));
  const env = { ...process.env, PATH: bin };
  assert.equal(missingPwsh(env), "needs pwsh");
  writeFileSync(join(bin, "pwsh"), "#!/bin/sh\n", { mode: 0o644 });
  assert.equal(missingPwsh(env), false);
  assert.throws(() => runPwsh([], { env }), ({ message, cause }) => cause?.code === "EACCES" && message.includes(cause.message) && /status null/.test(message));
});

test("the caller's environment reaches pwsh beside the switch", () => {
  const { DOTNET_MultiCoreJitMinNumCpus: limit, ...rest } = pwshEnv({ ONLY: "this" });
  assert.deepEqual(rest, { ONLY: "this" });
  assert.ok(parseInt(limit, 16) > 4096, "the runtime reads it as hexadecimal, and leaves the profile alone below that many CPUs");
});
