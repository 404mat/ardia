import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const CAPTURE_DIR = "plugins/cli/ts/src/browse/capture";
const NETWORK_FILE = `${CAPTURE_DIR}/network.ts`;
const HEADER_MAP_NAMES = new Set(["headers", "responseHeaders", "requestHeaders"]);
const HEADERS_METHODS = new Set(["get", "has", "forEach", "entries", "keys", "values", "getSetCookie"]);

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

function stringText(node) {
  const inner = unwrap(node);
  return inner && (ts.isStringLiteral(inner) || ts.isNoSubstitutionTemplateLiteral(inner)) ? inner.text : null;
}

function memberName(node) {
  const expr = unwrap(node);
  if (!expr) return null;
  if (ts.isPropertyAccessExpression(expr)) return expr.name.text;
  if (ts.isElementAccessExpression(expr)) return stringText(expr.argumentExpression);
  return null;
}

function isAssignmentTarget(node) {
  let current = node;
  while (
    current.parent &&
    (ts.isParenthesizedExpression(current.parent) ||
      ts.isNonNullExpression(current.parent) ||
      ts.isAsExpression(current.parent) ||
      ts.isSatisfiesExpression?.(current.parent) ||
      ts.isTypeAssertionExpression?.(current.parent))
  ) {
    current = current.parent;
  }
  return Boolean(
    current.parent &&
      ts.isBinaryExpression(current.parent) &&
      current.parent.operatorToken.kind === ts.SyntaxKind.EqualsToken &&
      current.parent.left === current,
  );
}

function isHeaderMapExpr(node, aliases) {
  const expr = unwrap(node);
  if (!expr) return false;
  if (ts.isIdentifier(expr)) return HEADER_MAP_NAMES.has(expr.text) || aliases.has(expr.text);
  if (ts.isCallExpression(expr)) {
    const callee = unwrap(expr.expression);
    if (callee && ts.isIdentifier(callee) && callee.text === "clipHeaders") return true;
    if (callee && ts.isIdentifier(callee) && callee.text === "record" && expr.arguments.length >= 1) {
      const key = memberName(expr.arguments[0]);
      return key !== null && HEADER_MAP_NAMES.has(key);
    }
  }
  return false;
}

function isObjectHasOwnCall(node) {
  const callee = unwrap(node.expression);
  if (!callee) return false;
  if (ts.isPropertyAccessExpression(callee)) {
    const target = unwrap(callee.expression);
    return Boolean(target && ts.isIdentifier(target) && target.text === "Object" && callee.name.text === "hasOwn");
  }
  if (ts.isElementAccessExpression(callee)) {
    const target = unwrap(callee.expression);
    return Boolean(target && ts.isIdentifier(target) && target.text === "Object" && stringText(callee.argumentExpression) === "hasOwn");
  }
  return false;
}

function collectHeaderAliases(sf) {
  const aliases = new Set();
  for (let changed = true, round = 0; changed && round < 6; round += 1) {
    changed = false;
    const visit = (node) => {
      if (
        ts.isVariableDeclaration(node) &&
        ts.isIdentifier(node.name) &&
        node.initializer &&
        isHeaderMapExpr(node.initializer, aliases) &&
        !aliases.has(node.name.text)
      ) {
        aliases.add(node.name.text);
        changed = true;
      }
      ts.forEachChild(node, visit);
    };
    visit(sf);
  }
  return aliases;
}

function caseSensitiveHeaderLookups(path, source) {
  const sf = ts.createSourceFile(`/${path}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const aliases = collectHeaderAliases(sf);
  const hits = [];
  const recordHit = (node) => {
    const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
    hits.push(`${path}:${line}`);
  };
  const visit = (node) => {
    if (ts.isElementAccessExpression(node) && isHeaderMapExpr(node.expression, aliases) && !isAssignmentTarget(node)) {
      recordHit(node);
    } else if (ts.isPropertyAccessExpression(node) && isHeaderMapExpr(node.expression, aliases)) {
      const allowedMethod =
        node.parent &&
        ts.isCallExpression(node.parent) &&
        node.parent.expression === node &&
        HEADERS_METHODS.has(node.name.text);
      if (!allowedMethod) recordHit(node);
    } else if (
      ts.isVariableDeclaration(node) &&
      ts.isObjectBindingPattern(node.name) &&
      node.initializer &&
      isHeaderMapExpr(node.initializer, aliases)
    ) {
      recordHit(node);
    } else if (
      ts.isBinaryExpression(node) &&
      node.operatorToken.kind === ts.SyntaxKind.InKeyword &&
      isHeaderMapExpr(node.right, aliases)
    ) {
      recordHit(node);
    } else if (
      ts.isCallExpression(node) &&
      isObjectHasOwnCall(node) &&
      node.arguments.length >= 1 &&
      isHeaderMapExpr(node.arguments[0], aliases)
    ) {
      recordHit(node);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return hits;
}

function containsToLowerCaseCall(rootNode) {
  let found = false;
  const visit = (node) => {
    if (found) return;
    if (ts.isCallExpression(node)) {
      const callee = unwrap(node.expression);
      if (callee && ts.isPropertyAccessExpression(callee) && callee.name.text === "toLowerCase") {
        found = true;
        return;
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(rootNode);
  return found;
}

function caseSensitiveMimeChecks(path, source) {
  const sf = ts.createSourceFile(`/${path}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const hits = [];
  let isTextualMimeNode = null;
  const findHelper = (node) => {
    if (ts.isFunctionDeclaration(node) && node.name?.text === "isTextualMime") isTextualMimeNode = node;
    ts.forEachChild(node, findHelper);
  };
  findHelper(sf);
  if (isTextualMimeNode === null) {
    hits.push(`${path}:1`);
  } else if (!isTextualMimeNode.body || !containsToLowerCaseCall(isTextualMimeNode.body)) {
    const line = sf.getLineAndCharacterOfPosition(isTextualMimeNode.getStart(sf)).line + 1;
    hits.push(`${path}:${line}`);
  }
  const visit = (node, insideHelper) => {
    const nowInside = insideHelper || node === isTextualMimeNode;
    if (ts.isIdentifier(node) && node.text === "TEXT_TYPES") {
      const isDeclName = ts.isVariableDeclaration(node.parent) && node.parent.name === node;
      if (!isDeclName && !nowInside) {
        const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
        hits.push(`${path}:${line}`);
      }
    }
    ts.forEachChild(node, (child) => visit(child, nowInside));
  };
  visit(sf, false);
  return hits;
}

test("CLI capture files match HTTP headers and textual MIME types case-insensitively (#20420)", () => {
  for (const bad of [
    'headers["Content-Type"]',
    'responseHeaders["Location"]',
    'requestHeaders?.["Accept"]',
    "headers[`content-type`]",
    "headers.location",
    'const h = clipHeaders(entry["headers"]); h["Content-Type"];',
    'clipHeaders(entry["headers"])["Content-Type"]',
    'const { "Content-Type": ct } = headers;',
    '"Content-Type" in headers',
    'Object.hasOwn(headers, "Content-Type")',
  ]) {
    assert.equal(caseSensitiveHeaderLookups("a.ts", bad).length, 1, bad);
  }
  for (const good of [
    'headerValue(headers, "content-type")',
    'Object.entries(headers).find(([n]) => n.toLowerCase() === "location")',
    'request.headers.get("host")',
    'entry["headers"]',
    'Object.entries(record(detail["headers"]))',
    'headers["content-type"] = "application/json"',
  ]) {
    assert.deepEqual(caseSensitiveHeaderLookups("a.ts", good), [], good);
  }
  const helper = 'function isTextualMime(m: string) { const l = m.toLowerCase(); return TEXT_TYPES.some((t) => l.includes(t)); }';
  assert.deepEqual(caseSensitiveMimeChecks("a.ts", helper), []);
  assert.equal(
    caseSensitiveMimeChecks("a.ts", `${helper}\nconst m = "Application/JSON"; TEXT_TYPES.some((t) => m.includes(t));`).length,
    1,
  );
  assert.equal(
    caseSensitiveMimeChecks("a.ts", "function isTextualMime(m: string) { return TEXT_TYPES.some((t) => m.includes(t)); }").length,
    1,
  );
  const captureFiles = readdirSync(join(root, CAPTURE_DIR))
    .filter((name) => name.endsWith(".ts") && !name.endsWith(".test.ts"))
    .sort()
    .map((name) => `${CAPTURE_DIR}/${name}`);
  assert.ok(captureFiles.includes(NETWORK_FILE), `expected ${NETWORK_FILE} in ${CAPTURE_DIR}`);
  assert.deepEqual(
    captureFiles.flatMap((path) => caseSensitiveHeaderLookups(path, read(path))),
    [],
    "use case-insensitive headerValue(...) instead of direct indexing on HTTP header maps",
  );
  assert.deepEqual(
    caseSensitiveMimeChecks(NETWORK_FILE, read(NETWORK_FILE)),
    [],
    "check textual MIME types through isTextualMime(...) which lowercases mimeType",
  );
});
