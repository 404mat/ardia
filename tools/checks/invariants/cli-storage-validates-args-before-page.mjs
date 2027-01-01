import assert from "node:assert/strict";
import { test } from "node:test";
import { read } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const STORAGE_FILE = "plugins/cli/ts/src/browse/commands/storage.ts";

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

function numberValue(node) {
  const inner = unwrap(node);
  return inner && ts.isNumericLiteral(inner) ? Number(inner.text) : null;
}

function isIdent(node, name) {
  const inner = unwrap(node);
  return Boolean(inner && ts.isIdentifier(inner) && inner.text === name);
}

function isEq(node, identName, value) {
  const expr = unwrap(node);
  if (!expr || !ts.isBinaryExpression(expr)) return false;
  if (
    expr.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken &&
    expr.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsToken
  ) {
    return false;
  }
  return (
    (isIdent(expr.left, identName) && stringText(expr.right) === value) ||
    (isIdent(expr.right, identName) && stringText(expr.left) === value)
  );
}

function neqValue(node, matcher) {
  const expr = unwrap(node);
  if (!expr || !ts.isBinaryExpression(expr)) return null;
  if (
    expr.operatorToken.kind !== ts.SyntaxKind.ExclamationEqualsEqualsToken &&
    expr.operatorToken.kind !== ts.SyntaxKind.ExclamationEqualsToken
  ) {
    return null;
  }
  if (matcher(expr.left)) return stringText(expr.right);
  if (matcher(expr.right)) return stringText(expr.left);
  return null;
}

function collectConjunction(node) {
  const expr = unwrap(node);
  if (!expr) return [];
  if (ts.isBinaryExpression(expr) && expr.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken) {
    return [...collectConjunction(expr.left), ...collectConjunction(expr.right)];
  }
  return [expr];
}

function isRejectsAllOf(expr, matcher, values) {
  const parts = collectConjunction(expr);
  if (parts.length !== values.length) return false;
  const seen = new Set();
  for (const part of parts) {
    const val = neqValue(part, matcher);
    if (val === null) return false;
    seen.add(val);
  }
  return values.every((value) => seen.has(value)) && seen.size === values.length;
}

function singleStatement(node) {
  if (!node) return null;
  if (ts.isBlock(node)) return node.statements.length === 1 ? node.statements[0] : null;
  return node;
}

function isUsageThrow(stmt) {
  const single = singleStatement(stmt);
  if (!single || !ts.isThrowStatement(single)) return false;
  const expr = unwrap(single.expression);
  return Boolean(expr && ts.isNewExpression(expr) && isIdent(expr.expression, "Usage"));
}

function extractNeedCall(stmt) {
  const single = singleStatement(stmt);
  if (!single || !ts.isExpressionStatement(single)) return null;
  const call = unwrap(single.expression);
  if (!call || !ts.isCallExpression(call) || !isIdent(call.expression, "need") || call.arguments.length < 2) {
    return null;
  }
  const arr = unwrap(call.arguments[0]);
  const count = numberValue(call.arguments[1]);
  if (!arr || !ts.isIdentifier(arr) || count === null) return null;
  return { arrayName: arr.text, count };
}

function isPageCall(node) {
  if (!ts.isCallExpression(node)) return false;
  const callee = unwrap(node.expression);
  if (!callee || !ts.isPropertyAccessExpression(callee) || callee.name.text !== "page") return false;
  const stateExpr = unwrap(callee.expression);
  if (!stateExpr || !ts.isPropertyAccessExpression(stateExpr) || stateExpr.name.text !== "state") return false;
  return isIdent(stateExpr.expression, "ctx");
}

function findFirstPageCall(sf, body) {
  let first = null;
  const visit = (node) => {
    if (isPageCall(node)) {
      if (first === null || node.getStart(sf) < first.getStart(sf)) first = node;
    }
    ts.forEachChild(node, visit);
  };
  visit(body);
  return first;
}

function findPostPageNeedCalls(sf, body, pageStart) {
  const found = [];
  const visit = (node) => {
    if (ts.isCallExpression(node) && isIdent(node.expression, "need") && node.getStart(sf) >= pageStart) {
      found.push(sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1);
    }
    ts.forEachChild(node, visit);
  };
  visit(body);
  return found;
}

function checkStorageArgValidation(source) {
  const sf = ts.createSourceFile(`/${STORAGE_FILE}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  let fn = null;

  for (const stmt of sf.statements) {
    if (ts.isFunctionDeclaration(stmt) && stmt.name?.text === "cmdStorage") {
      fn = stmt;
      break;
    }
  }

  if (!fn || !fn.body) {
    problems.push("missing cmdStorage function body");
    return problems;
  }

  const pageCall = findFirstPageCall(sf, fn.body);
  if (!pageCall) {
    problems.push("cmdStorage: missing ctx.state.page() call");
    return problems;
  }

  const pageStart = pageCall.getStart(sf);
  for (const line of findPostPageNeedCalls(sf, fn.body, pageStart)) {
    problems.push(`${STORAGE_FILE}:${line}: cmdStorage must validate arguments with need(...) before ctx.state.page()`);
  }

  const beforePage = fn.body.statements.filter((stmt) => stmt.getEnd() <= pageStart);
  let hasArgsNeed = false;
  let hasKindCheck = false;
  let hasSetNeed = false;
  let hasRemoveNeed = false;

  for (const stmt of beforePage) {
    const needCall = extractNeedCall(stmt);
    if (needCall && needCall.arrayName === "args" && needCall.count >= 1) hasArgsNeed = true;
    if (ts.isIfStatement(stmt) && !stmt.elseStatement) {
      if (isRejectsAllOf(stmt.expression, (node) => isIdent(node, "kind"), ["local", "session"]) && isUsageThrow(stmt.thenStatement)) {
        hasKindCheck = true;
      }
      const innerNeed = extractNeedCall(stmt.thenStatement);
      if (innerNeed) {
        if (isEq(stmt.expression, "op", "set") && innerNeed.arrayName === "rest" && innerNeed.count >= 2) hasSetNeed = true;
        if (isEq(stmt.expression, "op", "remove") && innerNeed.arrayName === "rest" && innerNeed.count >= 1) hasRemoveNeed = true;
      }
    }
  }

  if (!hasArgsNeed) problems.push("cmdStorage: missing unconditional need(args, 1, ...) before ctx.state.page()");
  if (!hasKindCheck) problems.push('cmdStorage: missing kind !== "local" && kind !== "session" Usage check before ctx.state.page()');
  if (!hasSetNeed) problems.push('cmdStorage: missing strict `if (op === "set") need(rest, 2, ...)` before ctx.state.page()');
  if (!hasRemoveNeed) problems.push('cmdStorage: missing strict `if (op === "remove") need(rest, 1, ...)` before ctx.state.page()');

  return problems;
}

test("cmdStorage validates required arguments before ctx.state.page() (#20595)", () => {
  assert.deepEqual(checkStorageArgValidation(read(STORAGE_FILE)), []);
});

test("cmdStorage argument invariant catches removed, weakened, or post-page need() and kind checks", () => {
  const source = read(STORAGE_FILE);
  const argsNeed = '  need(args, 1, "storage local|session [get [key] | set <key> <value> | clear | remove <key>]");';
  const kindCheck = '  if (kind !== "local" && kind !== "session") throw new Usage("storage takes local or session");';
  const removeNeed = '  if (op === "remove") need(rest, 1, `storage ${kind} remove <key>`);';
  const setNeed = '  if (op === "set") need(rest, 2, `storage ${kind} set <key> <value>`);';
  const storagePage = "  const page = await ctx.state.page();\n  if (op !== \"get\") refuseOnBorrowed(ctx, page, `${op} the ${kind} storage of`);";

  const mutations = [
    [argsNeed, ""],
    [kindCheck, ""],
    [removeNeed, ""],
    [`${removeNeed}\n${storagePage}`, `${storagePage}\n${removeNeed}`],
    [removeNeed, '  if (op === "remove") need(rest, 0, `storage ${kind} remove <key>`);'],
    [removeNeed, '  if (op === "remove" && rest.length > 0) need(rest, 1, `storage ${kind} remove <key>`);'],
    [setNeed, ""],
    [`${setNeed}\n${removeNeed}\n${storagePage}`, `${removeNeed}\n${storagePage}\n${setNeed}`],
    [setNeed, '  if (op === "set") need(rest, 1, `storage ${kind} set <key> <value>`);'],
  ];

  for (const [target, replacement] of mutations) {
    assert.ok(source.includes(target), `expected target in ${STORAGE_FILE}: ${target}`);
    const mutated = source.replace(target, replacement);
    assert.notEqual(mutated, source);
    assert.ok(checkStorageArgValidation(mutated).length > 0, `expected invariant failure for mutation: ${replacement || "<removed>"}`);
  }
});
