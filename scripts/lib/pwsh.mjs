import assert from "node:assert/strict";
import { spawn, spawnSync } from "node:child_process";

export const pwshEnv = (env = process.env) => ({ ...env, DOTNET_MultiCoreJitMinNumCpus: "FFFF" });

export const missingPwsh = (env) => spawnSync("pwsh", ["-v"], { env: pwshEnv(env) }).error?.code === "ENOENT" && "needs pwsh";

export const noPwsh = missingPwsh();

export const spawnPwsh = (args, { env, ...options } = {}) => spawn("pwsh", args, { ...options, env: pwshEnv(env) });

const ending = ({ status, signal, stdout, stderr }) => `status ${status}, signal ${signal}\nstderr:\n${stderr}\nstdout:\n${stdout}`;

export function runPwsh(args, { env, ...options } = {}) {
  const result = spawnSync("pwsh", args, { encoding: "utf8", ...options, env: pwshEnv(env) });
  if (result.error) throw new Error(`${result.error.message}: ${ending(result)}`, { cause: result.error });
  return result;
}

export function pwshOutput(args, options) {
  const result = runPwsh(args, options);
  assert.equal(result.status, 0, `pwsh ended with ${ending(result)}`);
  return result.stdout;
}
