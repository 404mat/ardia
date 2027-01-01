import { expect, test } from "bun:test";
import { readdirSync, readFileSync, statSync } from "node:fs";
import path from "node:path";
import { MAX_TIMEOUT } from "../src/call-cli.ts";
import { commandHelp } from "../src/browse/help.ts";
import { FIND_ACTIONS } from "../src/browse/commands/find.ts";
import { CALL_TIMEOUT } from "../src/control.ts";
import { SKILL_FILES } from "../src/skill-files.ts";
import { unitMillis } from "../src/util/duration.ts";

const PLAIN_SECONDS = /^(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/u;

function parseCallTimeoutSeconds(token: string): number {
  const millis = unitMillis(token);
  if (millis !== undefined) return millis / 1000;
  return PLAIN_SECONDS.test(token) ? Number(token) : Number.NaN;
}

function handoffCallProblems(line: string): string[] {
  const problems: string[] = [];
  if (!line.includes("-p tab=<appTabId>")) problems.push("missing -p tab=<appTabId>");
  const secondsToken = line.match(/(?:^|\s)(?:-p|--param)\s+seconds:=(\S+)/u)?.[1];
  let seconds = 300;
  if (secondsToken !== undefined) {
    if (!/^\d+$/u.test(secondsToken)) {
      problems.push(`invalid seconds token ${secondsToken}`);
      seconds = Number.NaN;
    } else {
      seconds = Number(secondsToken);
    }
  }
  if (!Number.isInteger(seconds) || seconds < 1 || seconds > 600) {
    problems.push(`seconds out of range: ${secondsToken ?? "default"}`);
  }
  const timeoutToken = line.match(/(?:^|\s)--timeout(?:=|\s+)(\S+)/u)?.[1];
  if (timeoutToken === undefined) {
    problems.push("missing --timeout");
  } else {
    const timeout = parseCallTimeoutSeconds(timeoutToken);
    if (!Number.isFinite(timeout) || timeout <= 0) problems.push(`invalid --timeout ${timeoutToken}`);
    else if (!(timeout > seconds)) problems.push(`--timeout ${timeoutToken} does not outlast ${seconds}s`);
    else if (timeout > MAX_TIMEOUT) problems.push(`--timeout ${timeoutToken} exceeds ${MAX_TIMEOUT}s`);
  }
  return problems;
}

const SKILL_DIR = path.resolve(import.meta.dir, "..", "assets", "skill");
const ACTION_WORDS = FIND_ACTIONS.join("|");
const BARE_FIND_ROLE = new RegExp(
  `\\bfind\\s+role\\s+(?!(?:${ACTION_WORDS})\\b)\\S+\\s+--name\\s+(?:"[^"]+"|'[^']+'|\\S+)(?![^\\n\`.;)]*\\b(?:${ACTION_WORDS})\\b)`,
  "u",
);

function walk(dir: string): string[] {
  return readdirSync(dir).flatMap((name) => {
    const full = path.join(dir, name);
    return statSync(full).isDirectory() ? walk(full) : [path.relative(SKILL_DIR, full).split(path.sep).join("/")];
  });
}

test("every file under assets/skill is embedded, with the same text, and nothing else is", () => {
  const onDisk = walk(SKILL_DIR).sort();
  expect(SKILL_FILES.map(([name]) => name).sort()).toEqual(onDisk);
  for (const [name, text] of SKILL_FILES) expect(text, name).toBe(readFileSync(path.join(SKILL_DIR, name), "utf8"));
});

test("SKILL.md, embedded skill assets, and find help warn that bare find clicks by default and never present bare find as read-only", () => {
  const embedded = new Map(SKILL_FILES);
  const skill = embedded.get("SKILL.md") ?? "";
  const commands = embedded.get("references/commands.md") ?? "";
  const troubleshooting = embedded.get("references/troubleshooting.md") ?? "";
  const findHelp = commandHelp("find");
  const allHelp = commandHelp("--all");

  expect(skill).toBe(readFileSync(path.join(SKILL_DIR, "SKILL.md"), "utf8"));
  expect(skill.split("\n").length).toBeLessThanOrEqual(80);
  expect(skill).toMatch(/`find` clicks by default/u);
  expect(skill).toMatch(/triggers `click`/u);
  expect(skill).toContain("ardia browse snapshot -i");
  expect(skill).toContain("ardia browse find role button --name Save text");
  expect(skill).toContain("ardia browse find role button --name Save is visible");

  expect("Find a control with find role button --name Save.").toMatch(BARE_FIND_ROLE);
  expect("`find role button --name Save`").toMatch(BARE_FIND_ROLE);
  expect("`find role button --name Save text`").not.toMatch(BARE_FIND_ROLE);
  expect("`find role button --name Save is visible`").not.toMatch(BARE_FIND_ROLE);
  expect("`find role button --name Save click`").not.toMatch(BARE_FIND_ROLE);

  for (const [name, text] of SKILL_FILES) {
    expect(text, `${name} must not show bare find role ... --name ... without an explicit action`).not.toMatch(BARE_FIND_ROLE);
  }
  expect(findHelp).not.toMatch(BARE_FIND_ROLE);
  expect(allHelp).not.toMatch(BARE_FIND_ROLE);

  expect(commands).toContain("action defaults to click (triggers side effects); pass text, hover, or is <state> to inspect without clicking");
  expect(troubleshooting).toContain("Bare `find` (no action) defaults to `click`");
  expect(findHelp).toContain("Bare `find` (with no action) clicks the matched element and triggers side effects.");
  expect(findHelp).toContain("find role button --name Save text");
  expect(findHelp).toContain("find role button --name Save is visible");
  expect(allHelp).toContain("omitting [action] clicks the match (triggers side effects)");
});

test("the skill sends steps only the user can do to tabs.handoff, with a call timeout that outlasts the wait", () => {
  const embedded = new Map(SKILL_FILES);
  const skill = embedded.get("SKILL.md") ?? "";
  const automation = embedded.get("references/automation.md") ?? "";

  expect(skill).toContain("ardia call tabs.handoff");
  expect(automation).toContain("## Hand a tab to the user");
  expect(automation).toContain("ardia browse tab list --json");
  expect(automation).toContain("ardia call tabs.challenge -p tab=<appTabId>");
  expect(automation).toContain(`${CALL_TIMEOUT} s`);
  for (const outcome of ["done", "cancelled", "timeout", "closed"]) {
    expect(automation).toContain(`\`${outcome}\``);
  }

  const handoffs = automation.split("\n").filter((line) => line.startsWith("ardia call tabs.handoff"));
  expect(handoffs.length).toBeGreaterThan(0);
  for (const line of handoffs) {
    expect(handoffCallProblems(line), line).toEqual([]);
  }

  expect(handoffCallProblems('ardia call tabs.handoff -p tab=<appTabId> -p reason="Sign in" -p seconds:=300 --timeout 320 --json')).toEqual([]);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320s")).toEqual([]);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 6m")).toEqual([]);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320ms").length).toBeGreaterThan(0);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300ms --timeout 320").length).toBeGreaterThan(0);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 300").length).toBeGreaterThan(0);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=600 --timeout 620").length).toBeGreaterThan(0);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300").length).toBeGreaterThan(0);
  expect(handoffCallProblems("ardia call tabs.handoff -p tab=t4 -p seconds:=300 --timeout 320").length).toBeGreaterThan(0);
});
