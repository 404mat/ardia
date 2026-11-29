import { execFileSync, spawnSync } from "node:child_process";
import { cpSync, existsSync, mkdirSync, readFileSync, realpathSync, rmSync, writeFileSync } from "node:fs";
import { join, resolve } from "node:path";

const NO_METRO = "127.0.0.1:1";

export const INJECTION_ENTITLEMENTS = ["com.apple.security.cs.allow-dyld-environment-variables", "com.apple.security.cs.disable-library-validation"];
export const BENCH_BUNDLE_ID = "com.ardia.browser.benchtest";
export const BENCH_BUNDLE_NAME = "Ardia Bench";
export const AD_HOC = "-";
const RESTRICTED_ENTITLEMENTS = [/^com\.apple\.developer\./, /^com\.apple\.application-identifier$/, /^com\.apple\.team-identifier$/, /^keychain-access-groups$/];
export const isRestrictedEntitlement = (key) => RESTRICTED_ENTITLEMENTS.some((pattern) => pattern.test(key));

const LSREGISTER = "/System/Library/Frameworks/CoreServices.framework/Frameworks/LaunchServices.framework/Support/lsregister";
const copiesToRemove = new Map();
let watchingExit = false;

export function removeCopies() {
  for (const [copy, files] of copiesToRemove) {
    spawnSync(LSREGISTER, ["-u", copy], { stdio: "ignore", timeout: CODESIGN_TIMEOUT_MS });
    for (const file of files) rmSync(file, { recursive: true, force: true });
  }
  copiesToRemove.clear();
}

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

export function untouchedCopy({ source, bundle, granted, missing }) {
  if (missing.length) return false;
  if (!bundle) return true;
  if (granted.includes(`<key>${DEBUG_ENTITLEMENT}</key>`)) return false;
  const shipped = join(source, "Contents/Resources/main.jsbundle");
  return existsSync(shipped) && (realpathSync(bundle) === realpathSync(shipped) || readFileSync(bundle).equals(readFileSync(shipped)));
}

const sealIntact = (app) => spawnSync("codesign", ["--verify", "--strict", "--deep", app], { stdio: "ignore", timeout: CODESIGN_TIMEOUT_MS }).status === 0;

const resignNeeded = (source) => new Error(`${source}'s signature doesn't cover its contents (was a resource edited without re-signing?): re-sign the source app`);

const plutil = (...args) => execFileSync("plutil", args, { encoding: "utf8", stdio: ["ignore", "pipe", "pipe"], timeout: CODESIGN_TIMEOUT_MS });

export function benchEntitlements(grantedJson, extra) {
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

export function signAsBenchCopy(copy, dir, entitlements) {
  const json = join(dir, "entitlements.json");
  const plist = join(dir, "entitlements.plist");
  writeFileSync(json, JSON.stringify(entitlements));
  plutil("-convert", "xml1", "-o", plist, json);
  rmSync(json, { force: true });
  const info = join(copy, "Contents/Info.plist");
  plutil("-replace", "CFBundleIdentifier", "-string", BENCH_BUNDLE_ID, info);
  plutil("-replace", "CFBundleName", "-string", BENCH_BUNDLE_NAME, info);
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
  const missing = extra.filter((key) => !granted.includes(`<key>${key}</key>`));
  const untouched = untouchedCopy({ source, bundle, granted, missing });
  rmSync(dir, { recursive: true, force: true });
  mkdirSync(dir, { recursive: true });
  if (!keep) removeOnExit(copy, [copy, join(dir, "entitlements.plist")]);
  execFileSync("cp", ["-cR", source, copy], { timeout: COPY_TIMEOUT_MS });
  if (untouched) {
    if (!sealIntact(copy)) throw resignNeeded(source);
    return copy;
  }
  const shipped = join(copy, "Contents/Resources/main.jsbundle");
  const swapped = !!bundle && !(existsSync(shipped) && readFileSync(bundle).equals(readFileSync(shipped)));
  if (swapped) cpSync(bundle, shipped);
  if (bundle) writeFileSync(join(copy, "Contents/Resources/ip.txt"), `${NO_METRO}\n`);
  signAsBenchCopy(copy, dir, benchEntitlements(grantedEntitlements(dir, granted), missing));
  return copy;
}
