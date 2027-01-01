import assert from "node:assert/strict";
import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const CLI_SRC_DIR = "plugins/cli/ts/src";
const STATE_WAIT_FILE = "plugins/cli/ts/src/browse/state/wait.ts";
const COMMANDS_WAIT_FILE = "plugins/cli/ts/src/browse/commands/wait.ts";
const MIN_MS_PRECISION = 9;
const MAX_MS_PRECISION = 14;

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

function isFunctionNode(node) {
  return (
    ts.isFunctionDeclaration(node) ||
    ts.isFunctionExpression(node) ||
    ts.isArrowFunction(node) ||
    ts.isMethodDeclaration(node)
  );
}

function functionNameOf(node) {
  if (!node) return null;
  if (
    (ts.isFunctionDeclaration(node) || ts.isFunctionExpression(node) || ts.isMethodDeclaration(node)) &&
    node.name &&
    ts.isIdentifier(node.name)
  ) {
    return node.name.text;
  }
  if (node.parent && ts.isVariableDeclaration(node.parent) && ts.isIdentifier(node.parent.name)) {
    return node.parent.name.text;
  }
  return null;
}

function lineOf(sf, node) {
  return sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
}

function isConstDeclarationList(node) {
  return Boolean(node && ts.isVariableDeclarationList(node) && (node.flags & ts.NodeFlags.Const) !== 0);
}

function collectFormatGAliases(sf) {
  const aliases = new Set(["formatG"]);
  for (const stmt of sf.statements) {
    if (!ts.isImportDeclaration(stmt) || !stmt.importClause?.namedBindings) continue;
    const bindings = stmt.importClause.namedBindings;
    if (!ts.isNamedImports(bindings)) continue;
    for (const element of bindings.elements) {
      const imported = element.propertyName ? element.propertyName.text : element.name.text;
      if (imported === "formatG") aliases.add(element.name.text);
    }
  }
  return aliases;
}

function collectBoundNames(name, out = []) {
  if (!name) return out;
  if (ts.isIdentifier(name)) {
    out.push(name.text);
  } else if (ts.isObjectBindingPattern(name) || ts.isArrayBindingPattern(name)) {
    for (const element of name.elements) {
      if (ts.isBindingElement(element)) collectBoundNames(element.name, out);
    }
  }
  return out;
}

function collectScopeMaps(sf) {
  const nodeScope = new WeakMap();
  const visit = (node, parentScope, fnScope) => {
    if ((ts.isFunctionDeclaration(node) || ts.isClassDeclaration(node)) && node.name && ts.isIdentifier(node.name)) {
      parentScope.delete(node.name.text);
    }
    let scope = parentScope;
    if (
      ts.isSourceFile(node) ||
      ts.isBlock(node) ||
      ts.isModuleBlock(node) ||
      isFunctionNode(node) ||
      ts.isCatchClause(node) ||
      ts.isClassExpression(node) ||
      ts.isForStatement(node) ||
      ts.isForInStatement(node) ||
      ts.isForOfStatement(node)
    ) {
      scope = new Map(parentScope);
    }
    const nextFnScope = ts.isSourceFile(node) || isFunctionNode(node) ? scope : fnScope;
    if (isFunctionNode(node)) {
      if (node.name && ts.isIdentifier(node.name)) scope.delete(node.name.text);
      for (const param of node.parameters) {
        for (const name of collectBoundNames(param.name)) scope.delete(name);
      }
    }
    if (ts.isClassExpression(node) && node.name && ts.isIdentifier(node.name)) {
      scope.delete(node.name.text);
    }
    if (ts.isCatchClause(node) && node.variableDeclaration) {
      for (const name of collectBoundNames(node.variableDeclaration.name)) scope.delete(name);
    }
    if (ts.isVariableDeclaration(node)) {
      if (ts.isIdentifier(node.name) && node.initializer && isConstDeclarationList(node.parent)) {
        scope.set(node.name.text, node.initializer);
      } else {
        const names = collectBoundNames(node.name);
        for (const name of names) scope.delete(name);
        if (ts.isVariableDeclarationList(node.parent) && (node.parent.flags & (ts.NodeFlags.Const | ts.NodeFlags.Let)) === 0) {
          for (const name of names) nextFnScope?.delete(name);
        }
      }
    }
    nodeScope.set(node, scope);
    ts.forEachChild(node, (child) => visit(child, scope, nextFnScope));
  };
  visit(sf, new Map(), null);
  return nodeScope;
}

function resolveExpression(node, nodeScope, seen = new Set()) {
  const expr = unwrap(node);
  if (!expr) return null;
  if (ts.isIdentifier(expr)) {
    const scope = nodeScope.get(expr);
    const init = scope?.get(expr.text);
    if (!init || seen.has(init)) return expr;
    const nextSeen = new Set(seen);
    nextSeen.add(init);
    return resolveExpression(init, nodeScope, nextSeen);
  }
  return expr;
}

function evalConstNumber(node, nodeScope, seen = new Set()) {
  const expr = unwrap(node);
  if (!expr) return null;
  if (ts.isNumericLiteral(expr)) return Number(expr.text);
  if (ts.isPrefixUnaryExpression(expr)) {
    const inner = evalConstNumber(expr.operand, nodeScope, seen);
    if (inner === null) return null;
    if (expr.operator === ts.SyntaxKind.MinusToken) return -inner;
    if (expr.operator === ts.SyntaxKind.PlusToken) return inner;
    return null;
  }
  if (ts.isBinaryExpression(expr)) {
    const left = evalConstNumber(expr.left, nodeScope, seen);
    const right = evalConstNumber(expr.right, nodeScope, seen);
    if (left === null || right === null) return null;
    if (expr.operatorToken.kind === ts.SyntaxKind.PlusToken) return left + right;
    if (expr.operatorToken.kind === ts.SyntaxKind.MinusToken) return left - right;
    if (expr.operatorToken.kind === ts.SyntaxKind.AsteriskToken) return left * right;
    if (expr.operatorToken.kind === ts.SyntaxKind.SlashToken && right !== 0) return left / right;
    return null;
  }
  if (ts.isIdentifier(expr)) {
    const scope = nodeScope.get(expr);
    const init = scope?.get(expr.text);
    if (!init || seen.has(init)) return null;
    const nextSeen = new Set(seen);
    nextSeen.add(init);
    return evalConstNumber(init, nodeScope, nextSeen);
  }
  return null;
}

function isFormatGCall(node, aliases) {
  const expr = unwrap(node);
  if (!expr || !ts.isCallExpression(expr)) return false;
  const callee = unwrap(expr.expression);
  if (!callee) return false;
  if (ts.isIdentifier(callee)) return aliases.has(callee.text);
  if (ts.isPropertyAccessExpression(callee)) return callee.name.text === "formatG";
  if (ts.isElementAccessExpression(callee)) {
    const key = unwrap(callee.argumentExpression);
    return Boolean(key && (ts.isStringLiteral(key) || ts.isNoSubstitutionTemplateLiteral(key)) && key.text === "formatG");
  }
  return false;
}

function multipliesByThousand(node, nodeScope, seen = new Set()) {
  const expr = resolveExpression(node, nodeScope, seen);
  if (!expr || !ts.isBinaryExpression(expr)) return false;
  if (expr.operatorToken.kind !== ts.SyntaxKind.AsteriskToken) return false;
  const left = evalConstNumber(expr.left, nodeScope, seen);
  const right = evalConstNumber(expr.right, nodeScope, seen);
  return left === 1000 || right === 1000;
}

function isSafeFormatGCall(node, aliases, nodeScope) {
  const resolved = resolveExpression(node, nodeScope);
  if (!resolved || !isFormatGCall(resolved, aliases)) return { ok: false, why: "must use formatG(..., precision) with integer precision in 9..14" };
  if (resolved.arguments.length < 2) return { ok: false, why: "formatG omits precision and defaults to 6 digits (prints scientific notation >= 1,000,000ms)" };
  const precision = evalConstNumber(resolved.arguments[1], nodeScope);
  if (precision === null || !Number.isInteger(precision)) return { ok: false, why: "formatG millisecond precision must be a constant integer in 9..14" };
  if (precision < MIN_MS_PRECISION || precision > MAX_MS_PRECISION) {
    return { ok: false, why: `formatG millisecond precision ${precision} must be in ${MIN_MS_PRECISION}..${MAX_MS_PRECISION}` };
  }
  return { ok: true, why: null };
}

function flattenPlusParts(node) {
  const expr = unwrap(node);
  if (expr && ts.isBinaryExpression(expr) && expr.operatorToken.kind === ts.SyntaxKind.PlusToken) {
    return [...flattenPlusParts(expr.left), ...flattenPlusParts(expr.right)];
  }
  return [expr];
}

function literalTextOf(node) {
  const expr = unwrap(node);
  if (!expr) return null;
  if (ts.isStringLiteral(expr) || ts.isNoSubstitutionTemplateLiteral(expr)) return expr.text;
  return null;
}

function isOuterPlus(node) {
  const parent = node.parent;
  if (!parent) return true;
  if (ts.isBinaryExpression(parent) && parent.operatorToken.kind === ts.SyntaxKind.PlusToken) return false;
  if (ts.isParenthesizedExpression(parent)) return isOuterPlus(parent);
  return true;
}

function collectInterpolationSegments(sf) {
  const segments = [];
  const visit = (node) => {
    if (ts.isTemplateExpression(node)) {
      let before = node.head.text;
      for (const span of node.templateSpans) {
        const after = span.literal.text;
        segments.push({ node: span.expression, before, after });
        before = after;
      }
    } else if (ts.isBinaryExpression(node) && node.operatorToken.kind === ts.SyntaxKind.PlusToken && isOuterPlus(node)) {
      const parts = flattenPlusParts(node);
      for (let i = 0; i < parts.length; i += 1) {
        const part = parts[i];
        if (literalTextOf(part) !== null) continue;
        const before = i > 0 ? literalTextOf(parts[i - 1]) ?? "" : "";
        const after = i + 1 < parts.length ? literalTextOf(parts[i + 1]) ?? "" : "";
        segments.push({ node: part, before, after });
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return segments;
}

function isExported(node) {
  return Boolean(node.modifiers?.some((mod) => mod.kind === ts.SyntaxKind.ExportKeyword));
}

function findFunctionsByName(sf) {
  const map = new Map();
  const visit = (node) => {
    if (isFunctionNode(node)) {
      const name = functionNameOf(node);
      if (name !== null) map.set(name, node);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return map;
}

function containsCallTo(node, name) {
  let found = false;
  const visit = (current) => {
    if (found) return;
    if (ts.isCallExpression(current)) {
      const callee = unwrap(current.expression);
      if (callee && ts.isIdentifier(callee) && callee.text === name) {
        found = true;
        return;
      }
    }
    ts.forEachChild(current, visit);
  };
  visit(node);
  return found;
}

function hasTimedOutTemplate(node) {
  let found = false;
  const visit = (current) => {
    if (found) return;
    if (ts.isTemplateExpression(current) && /Timed out after\s*$/i.test(current.head.text)) {
      found = current.templateSpans.some((span) => /^\s*ms\b/i.test(span.literal.text));
      if (found) return;
    }
    ts.forEachChild(current, visit);
  };
  visit(node);
  return found;
}

function checkWaitTimeouts(file, source) {
  const sf = ts.createSourceFile(`/${file}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const aliases = collectFormatGAliases(sf);
  const nodeScope = collectScopeMaps(sf);
  const problems = [];
  const checkedAnchors = [];

  const checkCalls = (node) => {
    if (ts.isCallExpression(node) && isFormatGCall(node, aliases) && node.arguments.length >= 1) {
      if (multipliesByThousand(node.arguments[0], nodeScope)) {
        const result = isSafeFormatGCall(node, aliases, nodeScope);
        if (!result.ok) problems.push(`${file}:${lineOf(sf, node)}: ${result.why}`);
      }
    }
    ts.forEachChild(node, checkCalls);
  };
  checkCalls(sf);

  for (const segment of collectInterpolationSegments(sf)) {
    const isTimedOutMs = /Timed out after\s*$/i.test(segment.before) && /^\s*ms\b/i.test(segment.after);
    const isMsSuffix = /^\s*ms\b/i.test(segment.after);
    if (isTimedOutMs) {
      const result = isSafeFormatGCall(segment.node, aliases, nodeScope);
      if (!result.ok) problems.push(`${file}:${lineOf(sf, segment.node)}: Timed out after ...ms ${result.why}`);
      continue;
    }
    if (isMsSuffix) {
      const resolved = resolveExpression(segment.node, nodeScope);
      if (resolved && isFormatGCall(resolved, aliases)) {
        const result = isSafeFormatGCall(resolved, aliases, nodeScope);
        if (!result.ok) problems.push(`${file}:${lineOf(sf, segment.node)}: millisecond formatG ${result.why}`);
      }
    }
  }

  const functions = findFunctionsByName(sf);
  if (file === STATE_WAIT_FILE) {
    const timedOutFn = functions.get("timedOut");
    if (!timedOutFn || !isExported(timedOutFn) || !hasTimedOutTemplate(timedOutFn)) {
      problems.push(`${file}: missing exported timedOut() helper with Timed out after ...ms template`);
    } else {
      checkedAnchors.push(`${file}#timedOut`);
    }
    for (const name of ["waitUntil", "waitPageEvents"]) {
      const fn = functions.get(name);
      if (!fn || !containsCallTo(fn, "timedOut") || hasTimedOutTemplate(fn)) {
        problems.push(`${file}: ${name}() must delegate timeout errors to timedOut()`);
      } else {
        checkedAnchors.push(`${file}#${name}`);
      }
    }
  }
  if (file === COMMANDS_WAIT_FILE) {
    const fn = functions.get("waitProgressive");
    if (!fn || !containsCallTo(fn, "timedOut") || hasTimedOutTemplate(fn)) {
      problems.push(`${file}: waitProgressive() must delegate timeout errors to timedOut()`);
    } else {
      checkedAnchors.push(`${file}#waitProgressive`);
    }
  }

  return { problems, checkedAnchors };
}

function tsFilesUnder(dir) {
  const abs = join(root, dir);
  const out = [];
  for (const name of readdirSync(abs)) {
    const rel = `${dir}/${name}`;
    const full = join(root, rel);
    if (statSync(full).isDirectory()) out.push(...tsFilesUnder(rel));
    else if (name.endsWith(".ts") && !name.endsWith(".test.ts")) out.push(rel);
  }
  return out.sort();
}

test("CLI wait timeouts format plain milliseconds without 6-digit scientific notation (#20583)", () => {
  const files = tsFilesUnder(CLI_SRC_DIR);
  const problems = [];
  const seen = new Set();

  for (const file of files) {
    const result = checkWaitTimeouts(file, read(file));
    problems.push(...result.problems);
    for (const anchor of result.checkedAnchors) seen.add(anchor);
  }

  assert.deepEqual(problems, []);
  for (const anchor of [
    `${STATE_WAIT_FILE}#timedOut`,
    `${STATE_WAIT_FILE}#waitUntil`,
    `${STATE_WAIT_FILE}#waitPageEvents`,
    `${COMMANDS_WAIT_FILE}#waitProgressive`,
  ]) {
    assert.ok(seen.has(anchor), `expected invariant to inspect ${anchor}`);
  }
});

test("CLI wait timeout invariant rejects default formatG, bad precisions, bypasses, and indirect leaks", () => {
  const stateWait = read(STATE_WAIT_FILE);
  const commandsWait = read(COMMANDS_WAIT_FILE);

  const stateMutations = [
    ["formatG(timeout * 1000, TIMEOUT_MS_PRECISION)", "formatG(timeout * 1000)"],
    ["const TIMEOUT_MS_PRECISION = 12;", "const TIMEOUT_MS_PRECISION = 6;"],
    ["const TIMEOUT_MS_PRECISION = 12;", "const TIMEOUT_MS_PRECISION = 8;"],
    ["const TIMEOUT_MS_PRECISION = 12;", "const TIMEOUT_MS_PRECISION = 16;"],
    ["formatG(timeout * 1000, TIMEOUT_MS_PRECISION)", "formatG(timeout * 1000, undefined)"],
    ["formatG(timeout * 1000, TIMEOUT_MS_PRECISION)", "timeout * 1000"],
    ["formatG(timeout * 1000, TIMEOUT_MS_PRECISION)", "(timeout * 1000).toExponential()"],
    ["formatG(timeout * 1000, TIMEOUT_MS_PRECISION)", "(timeout * 1000).toPrecision(6)"],
    [
      "if (monotonic() >= deadline) throw timedOut(timeout, what);",
      "if (monotonic() >= deadline) throw new BrowseError(`Timed out after ${formatG(timeout * 1000)}ms waiting for ${what}`, null, \"timeout\");",
    ],
  ];
  for (const [target, replacement] of stateMutations) {
    assert.ok(stateWait.includes(target), `expected target in ${STATE_WAIT_FILE}: ${target}`);
    const mutated = stateWait.replace(target, replacement);
    assert.ok(checkWaitTimeouts(STATE_WAIT_FILE, mutated).problems.length > 0, `expected failure for ${replacement}`);
  }

  const commandTarget = "if (left <= 0) throw timedOut(timeout, what);";
  const commandReplacement = "if (left <= 0) throw new BrowseError(`Timed out after ${formatG(timeout * 1000)}ms waiting for ${what}`, null, \"timeout\");";
  assert.ok(commandsWait.includes(commandTarget));
  assert.ok(checkWaitTimeouts(COMMANDS_WAIT_FILE, commandsWait.replace(commandTarget, commandReplacement)).problems.length > 0);

  const badSnippets = [
    "const shown = formatG(timeout * 1000); throw new Error(`Timed out after ${shown}ms`);",
    "const msg = \"Timed out after \" + formatG(timeout * 1000) + \"ms waiting for \" + what;",
    "const msg = `Waited ${formatG(timeout * 1000)}ms`;",
    "const msg = `Timed out after ${formatG(timeout * 1000, prec)}ms`;",
    "import { formatG as g } from \"../../util/numbers.ts\"; const msg = `Timed out after ${g(timeout * 1000)}ms`;",
    "const msg = `Timed out after ${numbers.formatG(timeout * 1000)}ms`;",
    "const P = 12; function display(timeout: number, P: number) { return `Timed out after ${formatG(timeout * 1000, P)}ms`; }",
    "const P = 12; function display(timeout: number, { P }: { P: number }) { return `Timed out after ${formatG(timeout * 1000, P)}ms`; }",
    "const P = 12; function display(timeout: number) { let P = 12; P = 6; return `Timed out after ${formatG(timeout * 1000, P)}ms`; }",
    "const P = 12; function display(timeout: number, o: { P: number }) { const { P } = o; return `Timed out after ${formatG(timeout * 1000, P)}ms`; }",
    "const P = 12; function display(timeout: number, a: number[]) { const [, P] = a; return `Timed out after ${formatG(timeout * 1000, P)}ms`; }",
    "const P = 12; function display(timeout: number) { try { throw 6; } catch (P) { return `Timed out after ${formatG(timeout * 1000, P as number)}ms`; } }",
    "const P = 12; { function P() { return 6; } const msg = `Timed out after ${formatG(timeout * 1000, P as unknown as number)}ms`; }",
  ];
  for (const snippet of badSnippets) {
    assert.ok(checkWaitTimeouts("sample.ts", snippet).problems.length > 0, `expected failure for ${snippet}`);
  }

  const validSnippets = [
    "const msg = `Timed out after ${formatG(timeout * 1000, 12)}ms waiting for ${what}`;",
    "const P = 12; const s = formatG(timeout * 1000, P); const msg = `Timed out after ${s}ms`;",
    "const msg = `Ardia didn't answer in ${formatG(timeout)}s`;",
    "const msg = `No download finished in ${formatG(timeout)} s`;",
  ];
  for (const snippet of validSnippets) {
    assert.deepEqual(checkWaitTimeouts("sample.ts", snippet).problems, [], snippet);
  }
});
