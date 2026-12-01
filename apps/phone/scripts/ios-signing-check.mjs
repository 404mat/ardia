#!/usr/bin/env node
import { spawnSync } from "node:child_process";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const APP_GROUP = "group.com.ardia.browser.ios";
const PROVIDER = "com.apple.developer.authentication-services.autofill-credential-provider";
const SIBLINGS = ["ArdiaShare", "ArdiaWidgets", "ArdiaOpen"];

const TEXT_TAGS = new Set(["key", "string", "integer", "real", "data", "date"]);

export function parsePlist(document) {
  const framed = /^\s*(?:<\?xml[^>]*\?>\s*)?(?:<!DOCTYPE[^>]*>\s*)?<plist(?:\s[^>]*)?>([\s\S]*)<\/plist>\s*$/.exec(document);
  if (!framed || framed[1].includes("<plist") || framed[1].includes("</plist")) throw new Error("malformed plist");
  const xml = framed[1];
  const tokens = [...xml.matchAll(/<(\/?)(dict|array|key|string|integer|real|true|false|data|date)(\s*\/)?>([^<]*)/g)];
  if (xml.replace(/<(\/?)(dict|array|key|string|integer|real|true|false|data|date)(\s*\/)?>([^<]*)/g, "").trim()) throw new Error("malformed plist");
  if (tokens.some(([, closing, tag, selfClosing, body]) => body.trim() && (closing || selfClosing || !TEXT_TAGS.has(tag)))) throw new Error("malformed plist");
  let at = 0;
  const closes = (tag) => tokens[at] !== undefined && tokens[at][1] === "/" && tokens[at][2] === tag;
  const text = (raw) => raw.replace(/&lt;/g, "<").replace(/&gt;/g, ">").replace(/&quot;/g, '"').replace(/&apos;/g, "'").replace(/&amp;/g, "&");
  const value = () => {
    const [, closing, tag, selfClosing, body] = tokens[at++] ?? [];
    if (!tag || closing) throw new Error("malformed plist");
    if (tag === "true" || tag === "false") return tag === "true";
    if (tag === "dict") {
      const out = {};
      if (selfClosing) return out;
      while (at < tokens.length && !closes("dict")) {
        const [, keyClosing, keyTag, , keyBody] = tokens[at++];
        if (keyTag !== "key" || keyClosing || !closes("key")) throw new Error("malformed plist");
        at++;
        out[text(keyBody)] = value();
      }
      if (!closes("dict")) throw new Error("malformed plist");
      at++;
      return out;
    }
    if (tag === "array") {
      const out = [];
      if (selfClosing) return out;
      while (at < tokens.length && !closes("array")) out.push(value());
      if (!closes("array")) throw new Error("malformed plist");
      at++;
      return out;
    }
    if (selfClosing) return tag === "string" ? "" : null;
    if (!closes(tag)) throw new Error("malformed plist");
    at++;
    return tag === "integer" ? Number(body) : text(body);
  };
  const root = value();
  if (at !== tokens.length) throw new Error("malformed plist");
  return root;
}

const same = (actual, expected) => JSON.stringify(actual) === JSON.stringify(expected);

function signed(read, path, name, problems) {
  const { status, stdout } = read(path);
  if (status !== 0 || !stdout || !stdout.trim()) {
    problems.push(`${name}'s signature can't be read (codesign exited ${status})`);
    return null;
  }
  try {
    const root = parsePlist(stdout);
    if (root && typeof root === "object" && !Array.isArray(root)) return root;
  } catch {}
  problems.push(`${name}'s entitlements aren't a readable plist`);
  return null;
}

export function signingProblems({ app, defaultBrowser, entitlementsOf, infoValue }) {
  const problems = [];
  const autofill = join(app, "PlugIns", "ArdiaAutoFill.appex");
  const main = signed(entitlementsOf, app, "Ardia.app", problems);
  const extension = signed(entitlementsOf, autofill, "ArdiaAutoFill", problems);
  if (main) {
    const appId = main["application-identifier"];
    const team = typeof appId === "string" ? appId.split(".")[0] : "";
    if (!team || appId !== `${team}.com.ardia.browser.ios`) problems.push(`the app's application-identifier is ${appId}`);
    const logins = `${team}.com.ardia.browser.ios.logins`;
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
    const entitlements = signed(entitlementsOf, join(app, "PlugIns", `${sibling}.appex`), sibling, problems);
    if (entitlements && "keychain-access-groups" in entitlements) problems.push(`${sibling} can read a keychain group; only the app and ArdiaAutoFill may`);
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
