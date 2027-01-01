import assert from "node:assert/strict";
import { test } from "node:test";
import { read } from "../../../scripts/lib/gpui-source.mjs";

const constNumber = (path, name) => {
  const match = read(path).match(new RegExp(`\\bconst ${name}(?:\\s*:\\s*[\\w]+)?\\s*=\\s*(\\d+)`));
  assert.ok(match, `${path} declares ${name}`);
  return Number(match[1]);
};

const handoffOutcomes = () => {
  const source = read("crates/app/src/handoff.rs");
  const start = source.indexOf("impl Outcome {");
  assert.ok(start >= 0, "crates/app/src/handoff.rs implements Outcome");
  const body = source.slice(start, source.indexOf("\n}\n", start) + 2);
  const words = [...body.matchAll(/Outcome::\w+\s*=>\s*"([^"]+)"/g)].map((match) => match[1]);
  assert.ok(words.length >= 4, "Outcome::word lists every handoff outcome");
  return words;
};

const parseCallTimeoutSeconds = (token) => {
  const unitMatch = token.match(/^([0-9]+(?:\.[0-9]+)?)(ms|s|m)$/u);
  if (unitMatch) {
    const amount = Number(unitMatch[1]);
    const scale = unitMatch[2] === "ms" ? 0.001 : unitMatch[2] === "m" ? 60 : 1;
    return amount * scale;
  }
  return /^(?:[0-9]+\.?[0-9]*|\.[0-9]+)$/u.test(token) ? Number(token) : Number.NaN;
};

const handoffSectionOf = (automation) => {
  const heading = "## Hand a tab to the user";
  const start = automation.indexOf(heading);
  if (start < 0) return null;
  const rest = automation.slice(start + heading.length);
  const nextHeading = rest.search(/\n##\s/u);
  return nextHeading < 0 ? automation.slice(start) : automation.slice(start, start + heading.length + nextHeading);
};

const handoffProblems = (skill, automation, limits) => {
  const problems = [];
  if (!skill.includes("ardia call tabs.handoff")) problems.push("SKILL.md must point to ardia call tabs.handoff");
  const section = handoffSectionOf(automation);
  if (section === null) {
    problems.push("references/automation.md must include ## Hand a tab to the user");
    return problems;
  }
  if (!section.includes("ardia browse tab list --json")) problems.push("references/automation.md must show ardia browse tab list --json");
  if (!section.includes("ardia call tabs.challenge -p tab=<appTabId>")) problems.push("references/automation.md must show ardia call tabs.challenge -p tab=<appTabId>");
  if (!section.includes(`${limits.callTimeout} s`)) problems.push(`references/automation.md must mention ardia call's ${limits.callTimeout} s default timeout`);
  if (!section.includes(`${limits.maxText} characters`)) problems.push(`references/automation.md must mention the ${limits.maxText} characters limit`);
  for (const outcome of limits.outcomes) {
    if (!section.includes(`\`${outcome}\``)) problems.push(`references/automation.md must list outcome \`${outcome}\``);
  }
  const capMatch = section.match(/caps\s+`--timeout`\s+at\s+(\d+)\s*s\b/u);
  if (!capMatch) problems.push(`references/automation.md must document ardia call's ${limits.maxCallTimeout} s --timeout cap`);
  else if (Number(capMatch[1]) !== limits.maxCallTimeout) {
    problems.push(`references/automation.md documents --timeout cap ${capMatch[1]} s, expected ${limits.maxCallTimeout} s`);
  }
  const secondsProse = section.match(/`seconds`\s+defaults to\s+(\d+)\s+\(1[–-](\d+)\)/u);
  if (!secondsProse) {
    problems.push(`references/automation.md must document \`seconds\` default ${limits.defaultSeconds} (1–${limits.maxSeconds})`);
  } else {
    if (Number(secondsProse[1]) !== limits.defaultSeconds) {
      problems.push(`references/automation.md documents seconds default ${secondsProse[1]}, expected ${limits.defaultSeconds}`);
    }
    if (Number(secondsProse[2]) !== limits.maxSeconds) {
      problems.push(`references/automation.md documents seconds max ${secondsProse[2]}, expected ${limits.maxSeconds}`);
    }
  }
  const calls = section
    .split("\n")
    .map((line) => line.trim())
    .filter((line) => line.startsWith("ardia call tabs.handoff"));
  if (calls.length === 0) problems.push("references/automation.md must include an ardia call tabs.handoff example");
  for (const line of calls) {
    if (!line.includes("-p tab=<appTabId>")) problems.push(`tabs.handoff example must pass -p tab=<appTabId>: ${line}`);
    const secondsToken = line.match(/(?:^|\s)(?:-p|--param)\s+seconds:=(\S+)/u)?.[1];
    let seconds = limits.defaultSeconds;
    if (secondsToken !== undefined) {
      if (!/^\d+$/u.test(secondsToken)) {
        problems.push(`tabs.handoff seconds token must be whole seconds: ${secondsToken}`);
        seconds = Number.NaN;
      } else {
        seconds = Number(secondsToken);
      }
    }
    if (!Number.isInteger(seconds) || seconds < 1 || seconds > limits.maxSeconds) {
      problems.push(`tabs.handoff seconds (${seconds}) must be between 1 and ${limits.maxSeconds}: ${line}`);
    }
    const timeoutToken = line.match(/(?:^|\s)--timeout(?:=|\s+)(\S+)/u)?.[1];
    if (!timeoutToken) {
      problems.push(`tabs.handoff example must pass --timeout above ${seconds}s: ${line}`);
    } else {
      const timeout = parseCallTimeoutSeconds(timeoutToken);
      if (!Number.isFinite(timeout) || timeout <= 0) {
        problems.push(`tabs.handoff --timeout (${timeoutToken}) is not a valid duration: ${line}`);
      } else if (!(timeout > seconds)) {
        problems.push(`tabs.handoff --timeout (${timeoutToken}) must be greater than seconds (${seconds}): ${line}`);
      } else if (timeout > limits.maxCallTimeout) {
        problems.push(`tabs.handoff --timeout (${timeoutToken}) exceeds ardia call MAX_TIMEOUT (${limits.maxCallTimeout}): ${line}`);
      }
    }
  }
  return problems;
};

test("the agent skill documents tabs.handoff in agreement with the app and CLI limits", () => {
  const limits = {
    defaultSeconds: constNumber("crates/app/src/handoff.rs", "DEFAULT_SECONDS"),
    maxSeconds: constNumber("crates/app/src/handoff.rs", "MAX_SECONDS"),
    maxText: constNumber("crates/app/src/control_ops/handoff.rs", "MAX_TEXT"),
    callTimeout: constNumber("plugins/cli/ts/src/control.ts", "CALL_TIMEOUT"),
    maxCallTimeout: constNumber("plugins/cli/ts/src/call-cli.ts", "MAX_TIMEOUT"),
    outcomes: handoffOutcomes(),
  };
  const skill = read("plugins/cli/ts/assets/skill/SKILL.md");
  const automation = read("plugins/cli/ts/assets/skill/references/automation.md");
  assert.deepEqual(handoffProblems(skill, automation, limits), []);
});

test("the handoff skill invariant rejects stale limits, non-second units, missing or short timeouts, and session tab ids", () => {
  const limits = {
    defaultSeconds: 300,
    maxSeconds: 600,
    maxText: 200,
    callTimeout: 30,
    maxCallTimeout: 600,
    outcomes: ["done", "cancelled", "timeout", "closed"],
  };
  const validSkill = "Use `ardia call tabs.handoff`.";
  const defaultProse = "30 s by default (and caps `--timeout` at 600 s), `seconds` defaults to 300 (1–600), up to 200 characters, `done`, `cancelled`, `timeout`, `closed`.";
  const baseDoc = (cmd, prose = defaultProse) =>
    [
      "## Hand a tab to the user",
      "ardia browse tab list --json",
      "ardia call tabs.challenge -p tab=<appTabId> --json",
      cmd,
      prose,
    ].join("\n");
  assert.deepEqual(
    handoffProblems(validSkill, baseDoc('ardia call tabs.handoff -p tab=<appTabId> -p reason="Sign in" -p seconds:=300 --timeout 320 --json'), limits),
    [],
  );
  assert.deepEqual(
    handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320s"), limits),
    [],
  );
  assert.deepEqual(
    handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 6m"), limits),
    [],
  );
  assert.ok(handoffProblems("no handoff", baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=t4 -p seconds:=300 --timeout 320"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 300"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320ms"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300ms --timeout 320"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=600 --timeout 620"), limits).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=180 --timeout 200"), { ...limits, defaultSeconds: 180 }).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320"), { ...limits, maxSeconds: 900 }).length > 0);
  assert.ok(handoffProblems(validSkill, baseDoc("ardia call tabs.handoff -p tab=<appTabId> -p seconds:=300 --timeout 320"), { ...limits, maxCallTimeout: 900 }).length > 0);
});
