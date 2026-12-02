#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const APP_GROUP = "group.com.ardia.browser.ios";
const PROVIDER = "com.apple.developer.authentication-services.autofill-credential-provider";
const SIBLINGS = ["ArdiaShare", "ArdiaWidgets", "ArdiaOpen"];

export const plutil = (document) => {
  const run = spawnSync("plutil", ["-convert", "json", "-o", "-", "-"], { input: document, encoding: "utf8" });
  return { status: run.status, stdout: run.stdout ?? "" };
};

export function parsePlist(document, convert = plutil) {
  const end = typeof document === "string" ? document.indexOf("</plist>") : -1;
  if (end < 0 || document.slice(end + "</plist>".length).trim() !== "") throw new Error("malformed plist");
  const { status, stdout } = convert(document);
  if (status !== 0 || !stdout) throw new Error("malformed plist");
  return JSON.parse(stdout);
}

const onlyItsOwnGroup = (entitlements, team, logins) => {
  const own = entitlements["application-identifier"];
  const groups = entitlements["keychain-access-groups"];
  return Boolean(team) && typeof own === "string" && own.startsWith(`${team}.com.ardia.browser.ios.`) && own !== logins && same(groups, [own]);
};

const same = (actual, expected) => JSON.stringify(actual) === JSON.stringify(expected);

function signed(read, path, name, problems, convert) {
  const { status, stdout } = read(path);
  if (status !== 0 || !stdout || !stdout.trim()) {
    problems.push(`${name}'s signature can't be read (codesign exited ${status})`);
    return null;
  }
  try {
    const root = parsePlist(stdout, convert);
    if (root && typeof root === "object" && !Array.isArray(root)) return root;
  } catch {}
  problems.push(`${name}'s entitlements aren't a readable plist`);
  return null;
}

export function signingProblems({ app, defaultBrowser, entitlementsOf, infoValue, convert = plutil }) {
  const problems = [];
  const autofill = join(app, "PlugIns", "ArdiaAutoFill.appex");
  const main = signed(entitlementsOf, app, "Ardia.app", problems, convert);
  const extension = signed(entitlementsOf, autofill, "ArdiaAutoFill", problems, convert);
  const appId = main?.["application-identifier"];
  const team = typeof appId === "string" ? appId.split(".")[0] : "";
  const logins = `${team}.com.ardia.browser.ios.logins`;
  if (main) {
    if (!team || appId !== `${team}.com.ardia.browser.ios`) problems.push(`the app's application-identifier is ${appId}`);
    if (!same(main["com.apple.security.application-groups"], [APP_GROUP])) problems.push(`the app's app groups are ${JSON.stringify(main["com.apple.security.application-groups"])}, expected exactly ["${APP_GROUP}"]`);
    if (main[PROVIDER] !== true) problems.push("the app's signature lacks the AutoFill credential provider entitlement, without which iOS doesn't list ArdiaAutoFill");
    if (!same(main["keychain-access-groups"], [`${team}.com.ardia.browser.ios`, logins])) problems.push(`the app's keychain groups are ${JSON.stringify(main["keychain-access-groups"])}, expected its own group first, then ${logins}`);
    if (infoValue(app, "ArdiaLoginsAccessGroup") !== logins) problems.push(`the app's ArdiaLoginsAccessGroup is ${infoValue(app, "ArdiaLoginsAccessGroup")}, not ${logins}`);
    if ((main["com.apple.developer.web-browser"] === true) !== (defaultBrowser === "YES")) problems.push(`the app's signature carries the default browser entitlement: ${main["com.apple.developer.web-browser"] === true ? "YES" : "NO"}, expected ${defaultBrowser}`);
    if (extension) {
      if (extension["application-identifier"] !== `${team}.com.ardia.browser.ios.autofill`) problems.push(`ArdiaAutoFill's application-identifier is ${extension["application-identifier"]}, not ${team}.com.ardia.browser.ios.autofill`);
      if (!same(extension["keychain-access-groups"], [logins])) problems.push(`ArdiaAutoFill's keychain groups are ${JSON.stringify(extension["keychain-access-groups"])}, expected only ${logins}`);
      if (extension[PROVIDER] !== true) problems.push("ArdiaAutoFill's signature lacks the AutoFill credential provider entitlement");
      if (!same(extension["com.apple.security.application-groups"], [APP_GROUP])) problems.push(`ArdiaAutoFill's app groups are ${JSON.stringify(extension["com.apple.security.application-groups"])}, expected exactly ["${APP_GROUP}"]`);
      if (infoValue(autofill, "ArdiaLoginsAccessGroup") !== logins) problems.push(`ArdiaAutoFill's ArdiaLoginsAccessGroup is ${infoValue(autofill, "ArdiaLoginsAccessGroup")}, not ${logins}`);
    }
  }
  for (const sibling of SIBLINGS) {
    const entitlements = signed(entitlementsOf, join(app, "PlugIns", `${sibling}.appex`), sibling, problems, convert);
    if (entitlements && "keychain-access-groups" in entitlements && !onlyItsOwnGroup(entitlements, team, logins)) {
      problems.push(`${sibling} can read a keychain group other than its own default (${JSON.stringify(entitlements["keychain-access-groups"])}); only the app and ArdiaAutoFill may hold ${logins}`);
    }
  }
  return problems;
}

const codesign = (path) => {
  const run = spawnSync("codesign", ["-d", "--entitlements", "-", "--xml", path], { encoding: "utf8" });
  return { status: run.status, stdout: run.stdout ?? "" };
};

const plistValue = (bundle, key) => {
  const run = spawnSync("/usr/libexec/PlistBuddy", ["-c", `Print :${key}`, join(bundle, "Info.plist")], { encoding: "utf8" });
  return run.status === 0 ? run.stdout.trim() : undefined;
};

if (process.argv[1] === fileURLToPath(import.meta.url)) {
  const [app, defaultBrowser] = process.argv.slice(2);
  const problems = signingProblems({ app, defaultBrowser, entitlementsOf: codesign, infoValue: plistValue });
  for (const problem of problems) console.error(`release-ios: ${problem}`);
  process.exit(problems.length ? 1 : 0);
}
