import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const SRC_DIR = "plugins/cloud-vault/src";
const MASK_FILE = `${SRC_DIR}/mask.ts`;
const MATCHING_FILE = `${SRC_DIR}/matching.ts`;

function parseSource(path, source) {
  const kind = path.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  return ts.createSourceFile(path, source, ts.ScriptTarget.Latest, true, kind);
}

function unwrap(node) {
  let current = node;
  while (
    current &&
    (ts.isParenthesizedExpression(current) ||
      ts.isNonNullExpression(current) ||
      ts.isAsExpression(current) ||
      ts.isSatisfiesExpression?.(current) ||
      ts.isTypeAssertionExpression?.(current))
  ) {
    current = current.expression;
  }
  return current;
}

function visit(node, fn) {
  fn(node);
  ts.forEachChild(node, (child) => visit(child, fn));
}

function regexLiteralParts(node) {
  const text = node.text;
  const lastSlash = text.lastIndexOf("/");
  if (!text.startsWith("/") || lastSlash <= 0) return null;
  return { pattern: text.slice(1, lastSlash), flags: text.slice(lastSlash + 1) };
}

function isRegExpConstructor(node) {
  if (!ts.isNewExpression(node) && !ts.isCallExpression(node)) return false;
  const callee = unwrap(node.expression);
  return Boolean(callee && ts.isIdentifier(callee) && callee.text === "RegExp");
}

function staticString(node) {
  const expr = unwrap(node);
  return expr && (ts.isStringLiteral(expr) || ts.isNoSubstitutionTemplateLiteral(expr)) ? expr.text : null;
}

function isHttpHostRegexPattern(pattern) {
  const normalized = pattern.replace(/\\\//g, "/");
  const match = /https\?:\/\/(.*)/i.exec(normalized);
  if (!match) return false;
  const rest = match[1];
  return rest.includes("(") || rest.includes("[^");
}

function checkHostLabel(source) {
  const sf = parseSource(MASK_FILE, source);
  const issues = [];
  let found = null;
  for (const stmt of sf.statements) {
    if (ts.isFunctionDeclaration(stmt) && stmt.name?.text === "hostLabel") {
      const exported = stmt.modifiers?.some((mod) => mod.kind === ts.SyntaxKind.ExportKeyword);
      if (exported && stmt.body) found = stmt;
    }
  }
  if (!found) return [`${MASK_FILE}: missing exported hostLabel function`];
  let callsParseOrigin = false;
  visit(found.body, (node) => {
    if (ts.isCallExpression(node)) {
      const callee = unwrap(node.expression);
      if (callee && ts.isIdentifier(callee) && callee.text === "parseOrigin") callsParseOrigin = true;
    }
    if (ts.isRegularExpressionLiteral(node)) {
      issues.push(`${MASK_FILE}: hostLabel must delegate to parseOrigin instead of regex ${node.text}`);
    }
    if (ts.isNewExpression(node)) {
      const callee = unwrap(node.expression);
      if (callee && ts.isIdentifier(callee) && callee.text === "RegExp") {
        issues.push(`${MASK_FILE}: hostLabel must delegate to parseOrigin instead of new RegExp`);
      }
    }
  });
  if (!callsParseOrigin) issues.push(`${MASK_FILE}: hostLabel must call parseOrigin`);
  return issues;
}

function findDuplicateHttpHostRegexes(source, path) {
  const sf = parseSource(path, source);
  const hits = [];
  visit(sf, (node) => {
    if (ts.isRegularExpressionLiteral(node)) {
      const parts = regexLiteralParts(node);
      if (parts && isHttpHostRegexPattern(parts.pattern)) hits.push(`${path}: ${node.text}`);
    } else if (isRegExpConstructor(node) && node.arguments?.length) {
      const pattern = staticString(node.arguments[0]);
      if (pattern !== null && isHttpHostRegexPattern(pattern)) hits.push(`${path}: RegExp(${JSON.stringify(pattern)})`);
    }
  });
  return hits;
}

function extractOriginPattern(source) {
  const sf = parseSource(MATCHING_FILE, source);
  for (const stmt of sf.statements) {
    if (!ts.isVariableStatement(stmt)) continue;
    for (const decl of stmt.declarationList.declarations) {
      if (!ts.isIdentifier(decl.name) || decl.name.text !== "ORIGIN_PATTERN" || !decl.initializer) continue;
      const init = unwrap(decl.initializer);
      if (!init || !ts.isRegularExpressionLiteral(init)) return null;
      const parts = regexLiteralParts(init);
      return parts ? new RegExp(parts.pattern, parts.flags) : null;
    }
  }
  return null;
}

function checkOriginPattern(source) {
  const pattern = extractOriginPattern(source);
  if (!pattern) return [`${MATCHING_FILE}: missing ORIGIN_PATTERN regex literal`];
  const issues = [];
  const validCases = [
    ["http://[::1]:3000", "[::1]"],
    ["https://[2001:DB8::1]/login", "[2001:db8::1]"],
    ["http://user:pass@[::1]:8080/a", "[::1]"],
    ["https://[::ffff:192.0.2.1]:8443/path", "[::ffff:192.0.2.1]"],
    ["https://example.com\\login", "example.com"],
    ["https://[::1]\\login", "[::1]"],
    ["http://[::1]:3000\\login", "[::1]"],
    ["https://evil.example\\@good.example/x", "evil.example"],
  ];
  for (const [url, expected] of validCases) {
    const match = pattern.exec(url);
    const actual = match?.[2]?.toLowerCase() ?? null;
    if (actual !== expected) issues.push(`${MATCHING_FILE}: ORIGIN_PATTERN parsed ${url} as ${JSON.stringify(actual)}, expected ${JSON.stringify(expected)}`);
  }
  const rejectedCases = [
    "http://[::1",
    "http://[::1]evil.com",
    "https://[::1\\@good.example/",
    "http://[]/login",
    "http://[dead]/login",
  ];
  for (const url of rejectedCases) {
    if (pattern.exec(url) !== null) issues.push(`${MATCHING_FILE}: ORIGIN_PATTERN should reject ${url}`);
  }
  return issues;
}

test("cloud-vault routes http host parsing through parseOrigin with IPv6 and backslash handling (#20559)", () => {
  const oldMask = "export function hostLabel(url: string | null | undefined): string { const match = /^https?:\\/\\/(?:[^@/?#]*@)?([^/:?#]+)/i.exec(url ?? \"\"); return match ? match[1].toLowerCase() : \"\"; }";
  const pr20571Mask = "export function hostLabel(url: string | null | undefined): string { const match = /^https?:\\/\\/(?:[^@/?#]*@)?(\\[[0-9a-f:.]+\\]|[^/:?#]+)/i.exec(url ?? \"\"); return match ? match[1].toLowerCase() : \"\"; }";
  assert.ok(checkHostLabel(oldMask).length > 0);
  assert.ok(checkHostLabel(pr20571Mask).length > 0);
  assert.equal(findDuplicateHttpHostRegexes(oldMask, "plugins/cloud-vault/src/other.ts").length, 1);
  assert.equal(findDuplicateHttpHostRegexes(pr20571Mask, "plugins/cloud-vault/src/other.ts").length, 1);
  assert.deepEqual(findDuplicateHttpHostRegexes("const ok = /^https:/.test(u); const s = u.replace(/^https?:\\/\\//, \"\");", "plugins/cloud-vault/src/other.ts"), []);

  const missingBackslash = "const ORIGIN_PATTERN = /^(https?):\\/\\/(?:[^@/?#\\\\]*@)?(\\[[0-9a-f.]*:[0-9a-f.]*:[0-9a-f:.]*\\]|[^:/?#[\\]@\\\\]+)(?::(\\d{1,5}))?(?:[/?#]|$)/i;";
  const missingIpv6 = "const ORIGIN_PATTERN = /^(https?):\\/\\/(?:[^@/?#\\\\]*@)?([^:/?#[\\]@\\\\]+)(?::(\\d{1,5}))?(?:[/?#\\\\]|$)/i;";
  assert.ok(checkOriginPattern(missingBackslash).length > 0);
  assert.ok(checkOriginPattern(missingIpv6).length > 0);

  assert.deepEqual(checkHostLabel(read(MASK_FILE)), []);
  assert.deepEqual(checkOriginPattern(read(MATCHING_FILE)), []);

  const srcFiles = readdirSync(join(root, SRC_DIR))
    .filter((name) => /\.(?:ts|tsx)$/.test(name) && name !== "matching.ts")
    .sort();
  assert.ok(srcFiles.includes("mask.ts"));
  const duplicates = srcFiles.flatMap((name) => {
    const path = `${SRC_DIR}/${name}`;
    return findDuplicateHttpHostRegexes(read(path), path);
  });
  assert.deepEqual(duplicates, []);
});
