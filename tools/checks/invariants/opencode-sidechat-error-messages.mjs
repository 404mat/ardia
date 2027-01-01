import assert from "node:assert/strict";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const PLUGIN_SRC = "plugins/opencode-sidechat/src";
const RUNNER_FILE = `${PLUGIN_SRC}/runner.ts`;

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

function stringLiteral(node) {
  const expr = unwrap(node);
  return expr && (ts.isStringLiteral(expr) || ts.isNoSubstitutionTemplateLiteral(expr)) ? expr.text : null;
}

function isCallTo(node, name) {
  const expr = unwrap(node);
  return Boolean(expr && ts.isCallExpression(expr) && ts.isIdentifier(unwrap(expr.expression)) && unwrap(expr.expression).text === name);
}

function isMember(node, objectName, propName) {
  const expr = unwrap(node);
  return Boolean(
    expr &&
      ts.isPropertyAccessExpression(expr) &&
      ts.isIdentifier(unwrap(expr.expression)) &&
      unwrap(expr.expression).text === objectName &&
      expr.name.text === propName,
  );
}

function isFieldsOfMember(node, objectName, propName) {
  const expr = unwrap(node);
  return Boolean(expr && isCallTo(expr, "fieldsOf") && expr.arguments.length === 1 && isMember(expr.arguments[0], objectName, propName));
}

function isFieldsOfIdentifier(node, name) {
  const expr = unwrap(node);
  return Boolean(expr && isCallTo(expr, "fieldsOf") && expr.arguments.length === 1 && ts.isIdentifier(unwrap(expr.arguments[0])) && unwrap(expr.arguments[0]).text === name);
}

function visit(node, fn) {
  fn(node);
  ts.forEachChild(node, (child) => visit(child, fn));
}

function hasCallTo(node, name) {
  let found = false;
  visit(node, (child) => {
    if (isCallTo(child, name)) found = true;
  });
  return found;
}

function hasMethodCall(node, name) {
  let found = false;
  visit(node, (child) => {
    if (ts.isCallExpression(child)) {
      const callee = unwrap(child.expression);
      if (callee && ts.isPropertyAccessExpression(callee) && callee.name.text === name) found = true;
    }
  });
  return found;
}

function findTopLevelFunctions(sf) {
  const fns = new Map();
  for (const stmt of sf.statements) {
    if (ts.isFunctionDeclaration(stmt) && stmt.name && stmt.body) fns.set(stmt.name.text, stmt);
  }
  return fns;
}

function findTopLevelConst(sf, name) {
  for (const stmt of sf.statements) {
    if (!ts.isVariableStatement(stmt)) continue;
    for (const decl of stmt.declarationList.declarations) {
      if (ts.isIdentifier(decl.name) && decl.name.text === name) return decl.initializer ?? null;
    }
  }
  return null;
}

function isStrictEqString(node, identName, expected) {
  const expr = unwrap(node);
  if (!expr || !ts.isBinaryExpression(expr) || expr.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken) return false;
  const left = unwrap(expr.left);
  const right = unwrap(expr.right);
  return (
    (ts.isIdentifier(left) && left.text === identName && stringLiteral(right) === expected) ||
    (ts.isIdentifier(right) && right.text === identName && stringLiteral(left) === expected)
  );
}

function containsRetryCheck(node) {
  let found = false;
  visit(node, (child) => {
    if (isStrictEqString(child, "type", "retry")) found = true;
  });
  return found;
}

function containsErrorCheck(node) {
  let found = false;
  visit(node, (child) => {
    if (isStrictEqString(child, "type", "error") || isMember(child, "event", "error")) found = true;
  });
  return found;
}

function checkOpenCodeErrorParsing(source) {
  const sf = ts.createSourceFile(RUNNER_FILE, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const fns = findTopLevelFunctions(sf);
  const problems = [];

  const defaultError = findTopLevelConst(sf, "DEFAULT_ERROR");
  const defaultErrorText = defaultError ? stringLiteral(defaultError) : null;
  if (defaultErrorText === null || defaultErrorText.trim().length === 0) {
    problems.push("DEFAULT_ERROR must be a non-empty string literal");
  }

  for (const required of ["parseEvent", "nonEmptyTextOf", "firstNonEmptyText", "nestedErrorMessages", "errorMessageOf"]) {
    if (!fns.has(required)) problems.push(`missing function ${required}`);
  }
  if (problems.length > 0) return problems;

  const parseEvent = fns.get("parseEvent");
  let retryIf = null;
  let errorIf = null;
  visit(parseEvent.body, (node) => {
    if (!ts.isIfStatement(node)) return;
    if (retryIf === null && containsRetryCheck(node.expression)) retryIf = node;
    else if (errorIf === null && containsErrorCheck(node.expression)) errorIf = node;
  });
  if (retryIf === null) problems.push("parseEvent must skip retry events before error handling");
  if (errorIf === null) problems.push("parseEvent must handle error events");
  if (retryIf !== null && errorIf !== null && retryIf.getStart(sf) >= errorIf.getStart(sf)) {
    problems.push("parseEvent must check retry before error events");
  }
  if (errorIf !== null) {
    if (hasCallTo(errorIf.thenStatement, "textOf")) problems.push("parseEvent error branch must not call textOf");
    if (!hasCallTo(errorIf.thenStatement, "errorMessageOf")) problems.push("parseEvent error branch must call errorMessageOf");
  }

  for (const name of ["nonEmptyTextOf", "firstNonEmptyText", "nestedErrorMessages", "errorMessageOf"]) {
    if (hasCallTo(fns.get(name).body, "textOf")) problems.push(`${name} must not call textOf`);
  }

  const nonEmptyTextOf = fns.get("nonEmptyTextOf");
  if (!hasMethodCall(nonEmptyTextOf.body, "trim")) problems.push("nonEmptyTextOf must trim strings");
  let returnsNull = false;
  visit(nonEmptyTextOf.body, (node) => {
    if (ts.isReturnStatement(node) && node.expression && unwrap(node.expression).kind === ts.SyntaxKind.NullKeyword) {
      returnsNull = true;
    }
  });
  if (!returnsNull) problems.push("nonEmptyTextOf must return null for blank or non-string values");

  const nested = fns.get("nestedErrorMessages");
  const nestedErrorVars = new Set();
  const nestedDataVars = new Set();
  const rawParam = nested.parameters[0]?.name && ts.isIdentifier(nested.parameters[0].name) ? nested.parameters[0].name.text : null;
  visit(nested.body, (node) => {
    if (!ts.isVariableDeclaration(node) || !ts.isIdentifier(node.name) || !node.initializer) return;
    if (rawParam !== null && isFieldsOfIdentifier(node.initializer, rawParam)) nestedErrorVars.add(node.name.text);
  });
  visit(nested.body, (node) => {
    if (!ts.isVariableDeclaration(node) || !ts.isIdentifier(node.name) || !node.initializer) return;
    for (const errVar of nestedErrorVars) {
      if (isFieldsOfMember(node.initializer, errVar, "data")) nestedDataVars.add(node.name.text);
    }
  });
  let nestedArray = null;
  visit(nested.body, (node) => {
    if (nestedArray === null && ts.isReturnStatement(node) && node.expression && ts.isArrayLiteralExpression(unwrap(node.expression))) {
      nestedArray = unwrap(node.expression);
    }
  });
  if (nestedArray === null) {
    problems.push("nestedErrorMessages must return an array literal");
  } else {
    const items = nestedArray.elements;
    const errorMsgIdx = items.findIndex((el) => [...nestedErrorVars].some((v) => isMember(el, v, "message")));
    const dataMsgIdx = items.findIndex((el) => [...nestedDataVars].some((v) => isMember(el, v, "message")));
    const rawIdx = items.findIndex((el) => rawParam !== null && ts.isIdentifier(unwrap(el)) && unwrap(el).text === rawParam);
    if (errorMsgIdx < 0) problems.push("nestedErrorMessages must include error.message");
    if (dataMsgIdx < 0) problems.push("nestedErrorMessages must include data.message from fieldsOf(error.data)");
    if (errorMsgIdx >= 0 && dataMsgIdx >= 0 && errorMsgIdx >= dataMsgIdx) {
      problems.push("nestedErrorMessages must check error.message before data.message");
    }
    if (rawIdx < 0 || (dataMsgIdx >= 0 && rawIdx <= dataMsgIdx)) {
      problems.push("nestedErrorMessages must include raw after data.message");
    }
  }

  const errorMessageOf = fns.get("errorMessageOf");
  const eventDataVars = new Set();
  visit(errorMessageOf.body, (node) => {
    if (!ts.isVariableDeclaration(node) || !ts.isIdentifier(node.name) || !node.initializer) return;
    if (isFieldsOfMember(node.initializer, "event", "data")) eventDataVars.add(node.name.text);
  });
  let errorReturn = null;
  visit(errorMessageOf.body, (node) => {
    if (errorReturn === null && ts.isReturnStatement(node) && node.expression) errorReturn = unwrap(node.expression);
  });
  if (
    errorReturn === null ||
    !ts.isBinaryExpression(errorReturn) ||
    errorReturn.operatorToken.kind !== ts.SyntaxKind.QuestionQuestionToken
  ) {
    problems.push("errorMessageOf must return firstNonEmptyText(...) ?? DEFAULT_ERROR");
  } else {
    const right = unwrap(errorReturn.right);
    const rightLit = stringLiteral(right);
    const validFallback =
      (ts.isIdentifier(right) && right.text === "DEFAULT_ERROR") || (rightLit !== null && rightLit.trim().length > 0);
    if (!validFallback) problems.push("errorMessageOf fallback must be DEFAULT_ERROR or a non-empty string literal");
    const left = unwrap(errorReturn.left);
    if (!isCallTo(left, "firstNonEmptyText") || left.arguments.length !== 1 || !ts.isArrayLiteralExpression(unwrap(left.arguments[0]))) {
      problems.push("errorMessageOf must call firstNonEmptyText with an array literal");
    } else {
      const items = unwrap(left.arguments[0]).elements;
      const nestedIdx = items.findIndex(
        (el) =>
          ts.isSpreadElement(el) &&
          isCallTo(el.expression, "nestedErrorMessages") &&
          unwrap(el.expression).arguments.length === 1 &&
          isMember(unwrap(el.expression).arguments[0], "event", "error"),
      );
      const eventMsgIdx = items.findIndex((el) => isMember(el, "event", "message"));
      const eventDataMsgIdx = items.findIndex((el) => [...eventDataVars].some((v) => isMember(el, v, "message")));
      const errorNameIdx = items.findIndex((el) => {
        const expr = unwrap(el);
        return ts.isPropertyAccessExpression(expr) && expr.name.text === "name" && isFieldsOfMember(expr.expression, "event", "error");
      });
      if (nestedIdx < 0) problems.push("errorMessageOf must spread nestedErrorMessages(event.error)");
      if (eventMsgIdx < 0) problems.push("errorMessageOf must include event.message");
      if (eventDataMsgIdx < 0) problems.push("errorMessageOf must include eventData.message");
      if (errorNameIdx < 0) problems.push("errorMessageOf must include fieldsOf(event.error).name fallback");
      if (nestedIdx >= 0 && eventMsgIdx >= 0 && nestedIdx >= eventMsgIdx) {
        problems.push("errorMessageOf must check nestedErrorMessages(event.error) before event.message");
      }
      if (eventMsgIdx >= 0 && errorNameIdx >= 0 && eventMsgIdx >= errorNameIdx) {
        problems.push("errorMessageOf must check event.message before fieldsOf(event.error).name");
      }
    }
  }

  return problems;
}

function filesCallingJsonParse(dir) {
  const found = [];
  for (const name of readdirSync(join(root, dir)).sort()) {
    if (!/\.(?:ts|tsx)$/.test(name)) continue;
    const rel = `${dir}/${name}`;
    const kind = name.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
    const sf = ts.createSourceFile(rel, read(rel), ts.ScriptTarget.Latest, true, kind);
    let callsJsonParse = false;
    visit(sf, (node) => {
      if (ts.isCallExpression(node) && isMember(node.expression, "JSON", "parse")) callsJsonParse = true;
    });
    if (callsJsonParse) found.push(rel);
  }
  return found;
}

test("opencode-sidechat parses OpenCode 1.x and 2.x errors without blank short-circuits (#20534)", () => {
  assert.deepEqual(checkOpenCodeErrorParsing(read(RUNNER_FILE)), []);
  assert.deepEqual(filesCallingJsonParse(PLUGIN_SRC), [RUNNER_FILE]);
});

test("opencode-sidechat error invariant rejects regressions in parser rules", () => {
  const source = read(RUNNER_FILE);
  assert.ok(
    checkOpenCodeErrorParsing(source.replace("errorMessageOf(event)", "textOf(fieldsOf(event.error).message)")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace("return [error.message, data.message, error.data, raw];", "return [error.message, error.data, raw];")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace("return [error.message, data.message, error.data, raw];", "return [data.message, error.message, error.data, raw];")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace("const trimmed = value.trim();", "const trimmed = value;")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(
      source.replace(
        "      ...nestedErrorMessages(event.error),\n      ...nestedErrorMessages(properties.error),\n      event.message,\n      eventData.message,\n      properties.message,\n      fieldsOf(event.error).name,",
        "      ...nestedErrorMessages(event.error),\n      ...nestedErrorMessages(properties.error),\n      fieldsOf(event.error).name,\n      event.message,\n      eventData.message,\n      properties.message,",
      ),
    ).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace("      fieldsOf(event.error).name,\n", "")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace('  if (type === "retry") return null;\n', "")).length > 0,
  );
  assert.ok(
    checkOpenCodeErrorParsing(source.replace('const DEFAULT_ERROR = "OpenCode reported an error.";', 'const DEFAULT_ERROR = "   ";')).length > 0,
  );
});
