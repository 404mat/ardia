import assert from "node:assert/strict";
import { test } from "node:test";
import { read } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const SETTINGS_FILE = "plugins/cli/ts/src/browse/commands/settings.ts";
const USER_AGENT_METHOD = "Emulation.setUserAgentOverride";
const DEVICE_METHODS = new Set([
  "Emulation.setTouchEmulationEnabled",
  "Emulation.setDeviceMetricsOverride",
  USER_AGENT_METHOD,
]);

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

function propertyName(node) {
  if (!node) return null;
  if (ts.isIdentifier(node)) return node.text;
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) return node.text;
  return null;
}

function isEmptyStringLiteral(node) {
  return stringText(node) === "";
}

function fallsBackToEmptyString(node) {
  const expr = unwrap(node);
  if (!expr) return false;
  if (
    ts.isBinaryExpression(expr) &&
    (expr.operatorToken.kind === ts.SyntaxKind.QuestionQuestionToken ||
      expr.operatorToken.kind === ts.SyntaxKind.BarBarToken)
  ) {
    return isEmptyStringLiteral(expr.right);
  }
  if (ts.isConditionalExpression(expr)) {
    return isEmptyStringLiteral(expr.whenTrue) || isEmptyStringLiteral(expr.whenFalse);
  }
  return false;
}

function isSettingDeviceCheck(node) {
  const expr = unwrap(node);
  if (!expr || !ts.isBinaryExpression(expr)) return false;
  if (
    expr.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsEqualsToken &&
    expr.operatorToken.kind !== ts.SyntaxKind.EqualsEqualsToken
  ) {
    return false;
  }
  const left = unwrap(expr.left);
  const right = unwrap(expr.right);
  return (
    (left && ts.isIdentifier(left) && left.text === "setting" && stringText(right) === "device") ||
    (right && ts.isIdentifier(right) && right.text === "setting" && stringText(left) === "device")
  );
}

function isOverriddenCall(node) {
  const callee = unwrap(node.expression);
  return Boolean(callee && ts.isIdentifier(callee) && callee.text === "overridden");
}

function isPageSendCall(node) {
  const callee = unwrap(node.expression);
  if (!callee || !ts.isPropertyAccessExpression(callee) || callee.name.text !== "send") return false;
  const receiver = unwrap(callee.expression);
  return Boolean(receiver && ts.isIdentifier(receiver) && receiver.text === "page");
}

function checkSetDeviceOverrides(source) {
  const sf = ts.createSourceFile(`/${SETTINGS_FILE}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];

  let desktopAgentIsNull = false;
  let cmdSetNode = null;
  const findTopLevel = (node) => {
    if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.name.text === "DEVICES" && node.initializer) {
      const init = unwrap(node.initializer);
      if (init && ts.isObjectLiteralExpression(init)) {
        for (const prop of init.properties) {
          if (ts.isPropertyAssignment(prop) && propertyName(prop.name) === "desktop") {
            const value = unwrap(prop.initializer);
            if (value && ts.isArrayLiteralExpression(value) && value.elements.length >= 5) {
              const agentElem = unwrap(value.elements[4]);
              if (agentElem && agentElem.kind === ts.SyntaxKind.NullKeyword) desktopAgentIsNull = true;
            }
          }
        }
      }
    }
    if (ts.isFunctionDeclaration(node) && node.name?.text === "cmdSet") cmdSetNode = node;
    ts.forEachChild(node, findTopLevel);
  };
  findTopLevel(sf);

  if (!desktopAgentIsNull) problems.push("DEVICES.desktop must have null as its 5th (userAgent) element");
  if (!cmdSetNode || !cmdSetNode.body) {
    problems.push("missing cmdSet function body");
    return problems;
  }

  let deviceBranch = null;
  const findDeviceBranch = (node) => {
    if (deviceBranch !== null) return;
    if (ts.isIfStatement(node) && isSettingDeviceCheck(node.expression)) {
      deviceBranch = node;
      return;
    }
    ts.forEachChild(node, findDeviceBranch);
  };
  findDeviceBranch(cmdSetNode.body);

  if (deviceBranch === null) {
    problems.push('missing `if (setting === "device")` branch in cmdSet');
    return problems;
  }

  const statements = ts.isBlock(deviceBranch.thenStatement)
    ? deviceBranch.thenStatement.statements
    : [deviceBranch.thenStatement];
  const directCalls = new Set();
  const seen = new Map();

  for (const stmt of statements) {
    if (!ts.isExpressionStatement(stmt)) continue;
    const awaited = unwrap(stmt.expression);
    if (!awaited || !ts.isAwaitExpression(awaited)) continue;
    const call = unwrap(awaited.expression);
    if (!call || !ts.isCallExpression(call) || !isOverriddenCall(call) || call.arguments.length < 3) continue;
    const target = unwrap(call.arguments[0]);
    if (!target || !ts.isIdentifier(target) || target.text !== "page") continue;
    const method = stringText(call.arguments[1]);
    if (method === null || !DEVICE_METHODS.has(method)) continue;
    directCalls.add(call);
    seen.set(method, call.arguments[2]);
  }

  const visitBranch = (node) => {
    if (ts.isCallExpression(node)) {
      if (isOverriddenCall(node) && node.arguments.length >= 2) {
        const method = stringText(node.arguments[1]);
        if (method !== null && DEVICE_METHODS.has(method) && !directCalls.has(node)) {
          const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
          problems.push(`${SETTINGS_FILE}:${line}: ${method} must be awaited directly via overridden(page, ...)`);
        }
      } else if (isPageSendCall(node) && node.arguments.length >= 1) {
        const method = stringText(node.arguments[0]);
        if (method !== null && DEVICE_METHODS.has(method)) {
          const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
          problems.push(`${SETTINGS_FILE}:${line}: ${method} must go through overridden(page, ...) instead of page.send`);
        }
      }
    }
    ts.forEachChild(node, visitBranch);
  };
  visitBranch(deviceBranch.thenStatement);

  for (const method of DEVICE_METHODS) {
    if (!seen.has(method)) problems.push(`missing unconditional overridden(page, "${method}", ...) in set device`);
  }

  if (seen.has(USER_AGENT_METHOD)) {
    const params = unwrap(seen.get(USER_AGENT_METHOD));
    let uaInit = null;
    if (params && ts.isObjectLiteralExpression(params)) {
      for (const prop of params.properties) {
        if (ts.isPropertyAssignment(prop) && propertyName(prop.name) === "userAgent") uaInit = prop.initializer;
      }
    }
    if (!uaInit || !fallsBackToEmptyString(uaInit)) {
      problems.push(`${USER_AGENT_METHOD} userAgent must fall back to "" when the preset has no user agent`);
    }
  }

  return problems;
}

test("CLI set device always updates touch, metrics, and user-agent overrides including empty desktop clear (#20540)", () => {
  assert.deepEqual(checkSetDeviceOverrides(read(SETTINGS_FILE)), []);
});

test("CLI set device invariant catches conditional skips, missing empty fallback, and page.overrides bypasses", () => {
  const source = read(SETTINGS_FILE);
  const uaLine = 'await overridden(page, "Emulation.setUserAgentOverride", { userAgent: agent ?? "" });';
  const touchLine = 'await overridden(page, "Emulation.setTouchEmulationEnabled", { enabled: mobile });';
  const mutations = [
    [uaLine, 'if (agent) await overridden(page, "Emulation.setUserAgentOverride", { userAgent: agent });'],
    [uaLine, 'agent && (await overridden(page, "Emulation.setUserAgentOverride", { userAgent: agent }));'],
    [uaLine, 'agent ? await overridden(page, "Emulation.setUserAgentOverride", { userAgent: agent }) : undefined;'],
    [uaLine, 'await overridden(page, "Emulation.setUserAgentOverride", { userAgent: agent });'],
    [uaLine, 'await page.send("Emulation.setUserAgentOverride", { userAgent: agent ?? "" });'],
    [uaLine, ""],
    [touchLine, 'if (mobile) await overridden(page, "Emulation.setTouchEmulationEnabled", { enabled: mobile });'],
  ];
  for (const [target, replacement] of mutations) {
    assert.ok(source.includes(target), `expected target line in ${SETTINGS_FILE}: ${target}`);
    const mutated = source.replace(target, replacement);
    assert.notEqual(mutated, source);
    assert.ok(checkSetDeviceOverrides(mutated).length > 0, `expected invariant failure for mutation: ${replacement || "<removed>"}`);
  }
});
