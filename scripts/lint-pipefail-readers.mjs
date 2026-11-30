#!/usr/bin/env node
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const USAGE = `Usage: node scripts/lint-pipefail-readers.mjs [--help]

Finds pipelines whose last reader can exit before it has read all of its input (grep -q, -m or -l, head,
sed …q, awk … exit, read) in shell scripts and workflow steps that run under pipefail. When the reader exits
first, the writer's next write fails with SIGPIPE (141), pipefail makes the whole pipeline fail, and a match
reads as a miss (or set -e stops the script). It happens only when the writer is slow or writes in pieces, so
it shows up as a flake under load. Read all input instead: \`grep PAT >/dev/null\`, \`awk 'NR == 1'\`,
\`grep -q PAT <<<"$output"\`, or capture the output first. Exits 1 and lists each finding.`;

const SHELL_EXTENSIONS = /\.(sh|bash)$/;
const WORKFLOW = /^\.github\/(workflows|actions)\/.*\.ya?ml$/;
const SHEBANG = /^#!.*\b(ba|z|da)?sh\b/;
const PIPEFAIL_SET = /^[ \t]*set\b[^\n#]*-[a-zA-Z]*o[ \t]+pipefail\b|^[ \t]*set\b[^\n#]*-o[ \t]+pipefail\b/m;
const WORKFLOW_BASH = /^\s*shell:\s*bash\s*$/m;

const READERS = [
  ["grep that stops at its first match", /^(?:e|f)?grep\b[^|;&\n]*?\s(?:-[A-Za-z]*[qlm][A-Za-z0-9]*|--quiet|--silent|--max-count\S*|--files-with-matches)(?=\s|$)/],
  ["rg that stops at its first match", /^rg\b[^|;&\n]*?\s(?:-[A-Za-z]*[qlm][A-Za-z0-9]*|--quiet|--max-count\S*|--files-with-matches)(?=\s|$)/],
  ["head", /^head\b/],
  ["sed that quits early", /^sed\b[^|;&\n]*?(?:\d|;|\{|')\s*q\b/],
  ["awk that exits early", { test: (rest) => awkExitsEarly(rest) }],
  ["read of one line", /^read\b/],
];

const AWK_PROGRAM = /^awk\b(?:\s+-[Fv]\s*(?:'[^']*'|"[^"]*"|\S+)|\s+-\S+)*\s+'([^']*)'/;

function awkExitsEarly(rest) {
  const program = rest.match(AWK_PROGRAM);
  return Boolean(program) && /\bexit\b/.test(program[1].replace(/\bEND\s*\{[^}]*\}/g, ""));
}

export function runsUnderPipefail(path, text) {
  if (WORKFLOW.test(path)) return WORKFLOW_BASH.test(text) || PIPEFAIL_SET.test(text);
  return PIPEFAIL_SET.test(text);
}

export function isShellSource(path, text) {
  if (SHELL_EXTENSIONS.test(path) || WORKFLOW.test(path)) return true;
  if (/\.[A-Za-z0-9]+$/.test(path.split("/").pop())) return false;
  return SHEBANG.test(text.slice(0, 200));
}

function lineStart(text, index) {
  return text.lastIndexOf("\n", index - 1) + 1;
}

export function findEarlyReaders(path, text) {
  if (!isShellSource(path, text) || !runsUnderPipefail(path, text)) return [];
  const findings = [];
  const pipe = /(?<![|>])\|(?![|&])/g;
  let match;
  while ((match = pipe.exec(text))) {
    const start = lineStart(text, match.index);
    const before = text.slice(start, match.index);
    if (/^\s*#/.test(before)) continue;
    let rest = text.slice(match.index + 1);
    const lead = rest.match(/^(?:[ \t]|\\\n|\n)*/)[0];
    rest = rest.slice(lead.length);
    const reader = READERS.find(([, pattern]) => pattern.test(rest));
    if (!reader) continue;
    const at = match.index + 1 + lead.length;
    const line = text.slice(0, at).split("\n").length;
    const end = text.indexOf("\n", at);
    findings.push({ path, line, kind: reader[0], text: text.slice(at, end === -1 ? undefined : end).trim() });
  }
  return findings;
}

export function trackedShellFiles(root) {
  return execFileSync("git", ["-C", root, "ls-files", "-z"], { encoding: "utf8", maxBuffer: 64 << 20 })
    .split("\0")
    .filter(Boolean)
    .filter((path) => !path.startsWith("third_party/") && !path.includes("node_modules/"));
}

export function lintRepository(root) {
  const findings = [];
  for (const path of trackedShellFiles(root)) {
    if (!SHELL_EXTENSIONS.test(path) && !WORKFLOW.test(path) && /\.[A-Za-z0-9]+$/.test(path.split("/").pop())) continue;
    let text;
    try {
      text = readFileSync(join(root, path), "utf8");
    } catch {
      continue;
    }
    findings.push(...findEarlyReaders(path, text));
  }
  return findings;
}

export function describe(finding) {
  return `${finding.path}:${finding.line}: ${finding.kind} under pipefail: ${finding.text}`;
}

if (process.argv[1] && fileURLToPath(import.meta.url) === process.argv[1]) {
  if (process.argv.includes("--help") || process.argv.includes("-h")) {
    console.log(USAGE);
    process.exit(0);
  }
  const root = join(fileURLToPath(new URL(".", import.meta.url)), "..");
  const findings = lintRepository(root);
  for (const finding of findings) console.log(describe(finding));
  if (findings.length) {
    console.error(`\n${findings.length} early-exit reader(s) under pipefail. ${USAGE.split("\n\n")[1].replace(/\n/g, " ")}`);
    process.exit(1);
  }
}
