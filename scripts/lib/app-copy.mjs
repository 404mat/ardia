import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";

const NO_METRO = "127.0.0.1:1";

export const INJECTION_ENTITLEMENTS = ["com.apple.security.cs.allow-dyld-environment-variables", "com.apple.security.cs.disable-library-validation"];
export const BENCH_BUNDLE_ID = "com.ardia.browser.benchtest";
export const BENCH_BUNDLE_NAME = "Ardia Bench";
export const AD_HOC = "-";
const RESTRICTED_ENTITLEMENTS = [/^com\.apple\.developer\./, /^com\.apple\.application-identifier$/, /^com\.apple\.team-identifier$/, /^keychain-access-groups$/];
export const isRestrictedEntitlement = (key) => RESTRICTED_ENTITLEMENTS.some((pattern) => pattern.test(key));

const LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
const NOT_REGISTERED = /-10814\b/;
const copiesToRemove = new Map();
let watchingExit = false;

export function removeCopies({ remove = rmSync, unregister = (copy) => spawnSync(LSREGISTER, ["-u", copy], { stdio: ["ignore", "ignore", "pipe"], encoding: "utf8", timeout: CODESIGN_TIMEOUT_MS }) } = {}) {
  const failed = [];
  for (const [copy, files] of copiesToRemove) {
    try {
      const result = unregister(copy);
      const problem = unregisterProblem(result);
      if (problem) failed.push(`${copy}: ${problem}`);
    } catch (error) {
      failed.push(`${copy}: ${error.message}`);
    }
    for (const file of files) {
      try {
        remove(file, { recursive: true, force: true });
      } catch (error) {
        failed.push(`${file}: ${error.message}`);
      }
    }
  }
  copiesToRemove.clear();
  if (failed.length) process.stderr.write(`app-copy: couldn't remove ${failed.join("; ")}\n`);
  return failed;
}

export function unregisterProblem(result) {
  if (!result) return null;
  if (result.error) return `lsregister -u failed: ${result.error.code ?? result.error.message}`;
  if (result.status === 0 || (result.status === 1 && NOT_REGISTERED.test(String(result.stderr ?? "")))) return null;
  const said = String(result.stderr ?? "").trim().split("\n")[0];
  return `lsregister -u exited ${result.status ?? result.signal}${said ? ` (${said})` : ""}`;
}

export const keepCopy = (copy) => copiesToRemove.delete(copy);

function onSignal(signal) {
  if (process.listenerCount(signal) > 0) return;
  removeCopies();
  process.kill(process.pid, signal);
}

function removeOnExit(copy, files) {
  copiesToRemove.set(copy, files);
  if (watchingExit) return;
  watchingExit = true;
  process.on("exit", removeCopies);
  for (const signal of ["SIGINT", "SIGTERM", "SIGHUP"]) process.once(signal, onSignal);
}

export const CODESIGN_TIMEOUT_MS = 120000;
export const COPY_TIMEOUT_MS = 600000;
export function identityFromCodesign(result, app = "the app") {
  if (result.error) throw new Error(`codesign could not read ${app}'s signature: ${result.error.code ?? result.error.message}`);
  if (result.status !== 0) throw new Error(`codesign -dvv ${app} exited ${result.status ?? result.signal}: ${String(result.stderr ?? "").trim()}`);
  return String(result.stderr ?? "").match(/^Authority=(.+)$/m)?.[1] ?? "-";
}
export const signingIdentity = (app) => identityFromCodesign(spawnSync("codesign", ["-dvv", app], { encoding: "utf8", timeout: CODESIGN_TIMEOUT_MS }), app);

const DEBUG_ENTITLEMENT = "com.apple.security.get-task-allow";

const grantsAny = (granted, keys) => keys.some((key) => granted[key] !== undefined && granted[key] !== false);

export function untouchedCopy({ source, bundle, granted, grantedJson = {}, requested = [], missing }) {
  if (missing.length || requested.length) return false;
  if (grantsAny(grantedJson, INJECTION_ENTITLEMENTS) || INJECTION_ENTITLEMENTS.some((key) => granted.includes(`<key>${key}</key>`))) return false;
  if (!bundle) return true;
  if (granted.includes(`<key>${DEBUG_ENTITLEMENT}</key>`)) return false;
  const shipped = join(source, "Contents/Resources/main.jsbundle");
  return existsSync(shipped) && (realpathSync(bundle) === realpathSync(shipped) || readFileSync(bundle).equals(readFileSync(shipped)));
}

const sealIntact = (app) => spawnSync("codesign", ["--verify", "--strict", "--deep", app], { stdio: "ignore", timeout: CODESIGN_TIMEOUT_MS }).status === 0;

const resignNeeded = (source) => new Error(`${source}'s signature doesn't cover its contents (was a resource edited without re-signing?): re-sign the source app`);

const plutil = (...args) => execFileSync("plutil", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: CODESIGN_TIMEOUT_MS });

export function benchEntitlements(grantedJson, extra = []) {
  const kept = Object.fromEntries(Object.entries(grantedJson).filter(([key]) => !isRestrictedEntitlement(key)));
  for (const key of extra) kept[key] = true;
  return kept;
}

function grantedEntitlements(dir, granted) {
  if (!granted.trim()) return {};
  const raw = join(dir, "granted.plist");
  writeFileSync(raw, granted);
  try {
    return JSON.parse(plutil("-convert", "json", "-o", "-", raw));
  } finally {
    rmSync(raw, { force: true });
  }
}

const sourceEntitlements = (granted) => {
  const dir = mkdtempSync(join(tmpdir(), "app-copy-granted-"));
  try {
    return grantedEntitlements(dir, granted);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
};

export function benchCopyProblem(copy, { run = spawnSync } = {}) {
  const real = existsSync(copy) ? realpathSync(copy) : resolve(copy);
  if (real.startsWith("/Applications/")) return `${copy} is installed in /Applications (${real}); --prepared runs the app in place, so pass a prepared copy`;
  const verify = run("codesign", ["--verify", "--strict", "--deep", real], { encoding: "utf8", timeout: CODESIGN_TIMEOUT_MS });
  if (verify.error || verify.status !== 0) return `${copy}'s signature doesn't verify (${verify.error?.code ?? (String(verify.stderr ?? "").trim() || verify.status)})`;
  const described = run("codesign", ["-dvv", real], { encoding: "utf8", timeout: CODESIGN_TIMEOUT_MS });
  if (described.error || described.status !== 0) return `codesign couldn't read ${copy}'s signature (${described.error?.code ?? described.status})`;
  const signature = String(described.stderr ?? "");
  if (!/^Signature=adhoc$/m.test(signature) || /^Authority=/m.test(signature)) return `${copy} isn't signed ad hoc: delete it and run --only prepare again`;
  if (!new RegExp(`^Identifier=${BENCH_BUNDLE_ID.replaceAll(".", "\\.")}$`, "m").test(signature)) return `${copy} isn't signed as ${BENCH_BUNDLE_ID}: delete it and run --only prepare again`;
  const entitled = run("codesign", ["-d", "--entitlements", "-", "--xml", real], { encoding: "utf8", timeout: CODESIGN_TIMEOUT_MS });
  if (entitled.error || entitled.status !== 0) return `codesign couldn't read ${copy}'s entitlements (${entitled.error?.code ?? entitled.status})`;
  let granted;
  try {
    granted = sourceEntitlements(String(entitled.stdout ?? ""));
  } catch (error) {
    return `${copy}'s entitlements aren't a property list (${error.message})`;
  }
  const without = INJECTION_ENTITLEMENTS.filter((key) => granted[key] !== true);
  if (without.length) return `${copy} isn't a copy native-bench prepared (${without.join(", ")} not granted): run once without --prepared, or with --only prepare`;
  return null;
}

export function signAsBenchCopy(copy, dir, entitlements) {
  const json = join(dir, "entitlements.json");
  const plist = join(dir, "entitlements.plist");
  writeFileSync(json, JSON.stringify(benchEntitlements(entitlements)));
  plutil("-convert", "xml1", "-o", plist, json);
  rmSync(json, { force: true });
  const info = join(copy, "Contents/Info.plist");
  plutil("-replace", "CFBundleIdentifier", "-string", BENCH_BUNDLE_ID, info);
  plutil("-replace", "CFBundleName", "-string", BENCH_BUNDLE_NAME, info);
  plutil("-replace", "CFBundleDisplayName", "-string", BENCH_BUNDLE_NAME, info);
  rmSync(join(copy, "Contents/embedded.provisionprofile"), { force: true });
  execFileSync("codesign", ["--force", "--sign", AD_HOC, "--timestamp=none", "--options", "runtime", "--entitlements", plist, copy], { stdio: "inherit", timeout: CODESIGN_TIMEOUT_MS });
  if (!sealIntact(copy)) throw new Error(`${copy} didn't verify after signing it ad hoc`);
  return plist;
}

export function prepareApp(app, dir, { bundle = null, entitlements: extra = [], keep = false } = {}) {
  const installed = (path) => path.startsWith("/Applications/");
  if (installed(resolve(app))) throw new Error(`${app} is installed in /Applications: pass a build or a copy`);
  const source = realpathSync(resolve(app));
  if (installed(source)) throw new Error(`${app} is installed in /Applications: pass a build or a copy`);
  const copy = join(dir, "Ardia.app");
  const granted = execFileSync("codesign", ["-d", "--entitlements", "-", "--xml", source], { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: CODESIGN_TIMEOUT_MS });
  const grantedJson = sourceEntitlements(granted);
  const missing = extra.filter((key) => grantedJson[key] !== true);
  const untouched = untouchedCopy({ source, bundle, granted, grantedJson, requested: extra, missing });
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  removeOnExit(copy, [copy, join(dir, "entitlements.plist")]);
  execFileSync("cp", ["-cR", source, copy], { timeout: COPY_TIMEOUT_MS });
  if (untouched) {
    if (!sealIntact(copy)) throw resignNeeded(source);
  } else {
    const shipped = join(copy, "Contents/Resources/main.jsbundle");
    const swapped = !!bundle && !(existsSync(shipped) && readFileSync(bundle).equals(readFileSync(shipped)));
    if (swapped) cpSync(bundle, shipped);
    if (bundle) writeFileSync(join(copy, "Contents/Resources/ip.txt"), `${NO_METRO}\n`);
    signAsBenchCopy(copy, dir, benchEntitlements(grantedJson, missing));
  }
  if (keep) keepCopy(copy);
  return copy;
}
