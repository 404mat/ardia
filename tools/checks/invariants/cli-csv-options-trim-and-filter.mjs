import assert from "node:assert/strict";
import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const CLI_SRC_DIR = "plugins/cli/ts/src";
const SPACE_FILE = `${CLI_SRC_DIR}/util/space.ts`;
const TRACE_FILE = `${CLI_SRC_DIR}/browse/capture/trace.ts`;
const SETUP_FILE = `${CLI_SRC_DIR}/browse/commands/setup.ts`;
const SPLIT_CSV_ANCHOR = `${SPACE_FILE}#splitCsv`;

const NON_OPTION_OR_WIRE_SPLITS = new Set([
  `${CLI_SRC_DIR}/browse/args.ts#splitGlobals`,
  `${CLI_SRC_DIR}/browse/commands/batch.ts#splitGlobals`,
  `${CLI_SRC_DIR}/browse/request.ts#listed`,
  `${CLI_SRC_DIR}/browse/commands/setup.ts#osError`,
  `${CLI_SRC_DIR}/scripts/sourcemap.ts#SourceMap.constructor`,
  `${CLI_SRC_DIR}/telemetry-names.ts#knownFlags`,
  `${CLI_SRC_DIR}/util/unicode.ts#foldTable`,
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

function isCommaSplitCall(node) {
  if (!ts.isCallExpression(node)) return false;
  const callee = unwrap(node.expression);
  if (!callee || !ts.isPropertyAccessExpression(callee) || callee.name.text !== "split") return false;
  return node.arguments.length === 1 && stringText(node.arguments[0]) === ",";
}

function isTrimCall(node) {
  if (!ts.isCallExpression(node)) return false;
  const callee = unwrap(node.expression);
  if (!callee) return false;
  if (ts.isIdentifier(callee) && callee.text === "trimSpace") return true;
  if (
    (ts.isPropertyAccessExpression(callee) || ts.isPropertyAccessChain?.(callee)) &&
    callee.name.text === "trim"
  ) {
    return true;
  }
  return false;
}

function isSliceOneCall(node) {
  const inner = unwrap(node);
  if (!inner || !ts.isCallExpression(inner)) return false;
  const callee = unwrap(inner.expression);
  if (!callee || !ts.isPropertyAccessExpression(callee) || callee.name.text !== "slice") return false;
  if (inner.arguments.length !== 1) return false;
  const arg = unwrap(inner.arguments[0]);
  return Boolean(arg && ts.isNumericLiteral(arg) && arg.text === "1");
}

function isTrimmedSliceOne(node) {
  const inner = unwrap(node);
  if (!inner || !isTrimCall(inner)) return false;
  const callee = unwrap(inner.expression);
  if (ts.isIdentifier(callee) && callee.text === "trimSpace") {
    return inner.arguments.length === 1 && isSliceOneCall(inner.arguments[0]);
  }
  if (callee && (ts.isPropertyAccessExpression(callee) || ts.isPropertyAccessChain?.(callee))) {
    return isSliceOneCall(callee.expression);
  }
  return false;
}

function isStartsWithDash(node) {
  if (!ts.isCallExpression(node)) return false;
  const callee = unwrap(node.expression);
  if (!callee || !ts.isPropertyAccessExpression(callee) || callee.name.text !== "startsWith") return false;
  return node.arguments.length === 1 && stringText(node.arguments[0]) === "-";
}

function isExported(node) {
  return Boolean(node.modifiers?.some((mod) => mod.kind === ts.SyntaxKind.ExportKeyword));
}

function containsNode(rootNode, predicate) {
  let found = false;
  const visit = (node) => {
    if (found) return;
    if (predicate(node)) {
      found = true;
      return;
    }
    ts.forEachChild(node, visit);
  };
  visit(rootNode);
  return found;
}

function enclosingFunction(node) {
  let current = node.parent;
  while (current) {
    if (
      ts.isFunctionDeclaration(current) ||
      ts.isMethodDeclaration(current) ||
      ts.isConstructorDeclaration(current) ||
      ts.isFunctionExpression(current) ||
      ts.isArrowFunction(current)
    ) {
      return current;
    }
    current = current.parent;
  }
  return null;
}

function outerFunctionName(node) {
  let current = node.parent;
  while (current) {
    if (ts.isFunctionDeclaration(current) && current.name) return current.name.text;
    if (ts.isMethodDeclaration(current)) {
      const owner = current.parent && (ts.isClassDeclaration(current.parent) || ts.isClassExpression(current.parent)) ? current.parent.name?.text : null;
      const method = propertyName(current.name) ?? "<method>";
      return owner ? `${owner}.${method}` : method;
    }
    if (ts.isConstructorDeclaration(current)) {
      const owner = current.parent && (ts.isClassDeclaration(current.parent) || ts.isClassExpression(current.parent)) ? current.parent.name?.text : null;
      return owner ? `${owner}.constructor` : "constructor";
    }
    if (
      (ts.isArrowFunction(current) || ts.isFunctionExpression(current)) &&
      current.parent &&
      ts.isVariableDeclaration(current.parent) &&
      ts.isIdentifier(current.parent.name)
    ) {
      const isCallbackArg =
        current.parent.parent &&
        ts.isVariableDeclarationList(current.parent.parent);
      if (isCallbackArg) return current.parent.name.text;
    }
    current = current.parent;
  }
  return "<anonymous>";
}

function enclosingNamedOwner(node) {
  let current = node.parent;
  while (current) {
    if (ts.isFunctionDeclaration(current) && current.name) return current;
    if (ts.isMethodDeclaration(current) || ts.isConstructorDeclaration(current)) return current;
    if (
      (ts.isArrowFunction(current) || ts.isFunctionExpression(current)) &&
      current.parent &&
      ts.isVariableDeclaration(current.parent) &&
      ts.isIdentifier(current.parent.name) &&
      current.parent.parent &&
      ts.isVariableDeclarationList(current.parent.parent)
    ) {
      return current;
    }
    current = current.parent;
  }
  return null;
}

function collectAndTerms(expr) {
  const inner = unwrap(expr);
  if (inner && ts.isBinaryExpression(inner) && inner.operatorToken.kind === ts.SyntaxKind.AmpersandAmpersandToken) {
    return [...collectAndTerms(inner.left), ...collectAndTerms(inner.right)];
  }
  return inner ? [inner] : [];
}

function isParamId(expr, paramName) {
  const inner = unwrap(expr);
  return Boolean(inner && ts.isIdentifier(inner) && inner.text === paramName);
}

function isParamLength(expr, paramName) {
  const inner = unwrap(expr);
  return Boolean(
    inner &&
      ts.isPropertyAccessExpression(inner) &&
      inner.name.text === "length" &&
      isParamId(inner.expression, paramName),
  );
}

function isZeroLiteral(expr) {
  const inner = unwrap(expr);
  return Boolean(inner && ts.isNumericLiteral(inner) && Number(inner.text) === 0);
}

function isParamNonEmptyTerm(term, paramName) {
  const inner = unwrap(term);
  if (!inner) return false;
  if (isParamId(inner, paramName) || isParamLength(inner, paramName)) return true;
  if (ts.isCallExpression(inner)) {
    const callee = unwrap(inner.expression);
    if (callee && ts.isIdentifier(callee) && callee.text === "Boolean" && inner.arguments.length === 1) {
      return isParamId(inner.arguments[0], paramName) || isParamLength(inner.arguments[0], paramName);
    }
    return false;
  }
  if (ts.isPrefixUnaryExpression(inner) && inner.operator === ts.SyntaxKind.ExclamationToken) {
    const next = unwrap(inner.operand);
    if (next && ts.isPrefixUnaryExpression(next) && next.operator === ts.SyntaxKind.ExclamationToken) {
      return isParamId(next.operand, paramName) || isParamLength(next.operand, paramName);
    }
    return false;
  }
  if (ts.isBinaryExpression(inner)) {
    const op = inner.operatorToken.kind;
    if (op === ts.SyntaxKind.GreaterThanToken) {
      return isParamLength(inner.left, paramName) && isZeroLiteral(inner.right);
    }
    if (op === ts.SyntaxKind.LessThanToken) {
      return isZeroLiteral(inner.left) && isParamLength(inner.right, paramName);
    }
    if (op === ts.SyntaxKind.ExclamationEqualsEqualsToken || op === ts.SyntaxKind.ExclamationEqualsToken) {
      return (
        (isParamLength(inner.left, paramName) && isZeroLiteral(inner.right)) ||
        (isZeroLiteral(inner.left) && isParamLength(inner.right, paramName)) ||
        (isParamId(inner.left, paramName) && stringText(inner.right) === "") ||
        (stringText(inner.left) === "" && isParamId(inner.right, paramName))
      );
    }
  }
  return false;
}

function isNonEmptyFilterPredicate(arg) {
  const inner = unwrap(arg);
  if (!inner) return false;
  if (ts.isIdentifier(inner) && inner.text === "Boolean") return true;
  if (!ts.isArrowFunction(inner) && !ts.isFunctionExpression(inner)) return false;
  if (inner.parameters.length < 1) return false;
  const firstParam = inner.parameters[0];
  if (firstParam.dotDotDotToken || !ts.isIdentifier(firstParam.name)) return false;
  const paramName = firstParam.name.text;
  let returned = null;
  if (!ts.isBlock(inner.body)) {
    returned = inner.body;
  } else if (
    inner.body.statements.length === 1 &&
    ts.isReturnStatement(inner.body.statements[0]) &&
    inner.body.statements[0].expression
  ) {
    returned = inner.body.statements[0].expression;
  } else {
    return false;
  }
  return collectAndTerms(returned).some((term) => isParamNonEmptyTerm(term, paramName));
}

function isArrayChainTrimAndFilter(splitCall) {
  let hasTrim = false;
  let hasFilter = false;
  let current = splitCall;
  while (current.parent) {
    const parent = current.parent;
    if (ts.isParenthesizedExpression(parent) || ts.isNonNullExpression(parent) || ts.isAsExpression(parent)) {
      current = parent;
      continue;
    }
    if (ts.isPropertyAccessExpression(parent) && parent.expression === current && parent.parent && ts.isCallExpression(parent.parent)) {
      const method = parent.name.text;
      const call = parent.parent;
      if (method === "map") {
        if (call.arguments.some((arg) => containsNode(arg, isTrimCall))) hasTrim = true;
        current = call;
        continue;
      }
      if (method === "filter") {
        if (hasTrim && call.arguments.length >= 1 && isNonEmptyFilterPredicate(call.arguments[0])) hasFilter = true;
        current = call;
        continue;
      }
      current = call;
      continue;
    }
    break;
  }
  return { hasTrim, hasFilter, terminal: current };
}

function regexRejectsEmpty(literal) {
  if (!literal || !ts.isRegularExpressionLiteral(literal)) return false;
  const text = literal.text;
  const lastSlash = text.lastIndexOf("/");
  if (lastSlash <= 0) return false;
  const pattern = text.slice(1, lastSlash);
  const flags = text.slice(lastSlash + 1);
  try {
    return !new RegExp(pattern, flags).test("");
  } catch {
    return false;
  }
}

function isValidatedLocalSplit(varName, hasTrim, owner) {
  if (!owner || !owner.body) return false;
  if (hasTrim) {
    const validatesNonEmpty = containsNode(owner.body, (node) => {
      if (!ts.isCallExpression(node)) return false;
      const callee = unwrap(node.expression);
      if (!callee || !ts.isPropertyAccessExpression(callee)) return false;
      if (callee.name.text !== "some" && callee.name.text !== "every") return false;
      const receiver = unwrap(callee.expression);
      if (!receiver || !ts.isIdentifier(receiver) || receiver.text !== varName) return false;
      return containsNode(node, (inner) => {
        if (!ts.isCallExpression(inner)) return false;
        const innerCallee = unwrap(inner.expression);
        return Boolean(
          innerCallee &&
            ts.isPropertyAccessExpression(innerCallee) &&
            innerCallee.name.text === "test" &&
            regexRejectsEmpty(unwrap(innerCallee.expression)),
        );
      });
    });
    if (validatesNonEmpty) return true;
  }

  const checksExactLength = containsNode(owner.body, (node) => {
    if (!ts.isBinaryExpression(node)) return false;
    const op = node.operatorToken.kind;
    if (
      op !== ts.SyntaxKind.ExclamationEqualsEqualsToken &&
      op !== ts.SyntaxKind.EqualsEqualsEqualsToken &&
      op !== ts.SyntaxKind.ExclamationEqualsToken &&
      op !== ts.SyntaxKind.EqualsEqualsToken
    ) {
      return false;
    }
    const isLen = (side) => {
      const expr = unwrap(side);
      return Boolean(
        expr &&
          ts.isPropertyAccessExpression(expr) &&
          expr.name.text === "length" &&
          ts.isIdentifier(unwrap(expr.expression)) &&
          unwrap(expr.expression).text === varName,
      );
    };
    const isTwo = (side) => {
      const expr = unwrap(side);
      return Boolean(expr && ts.isNumericLiteral(expr) && expr.text === "2");
    };
    return (isLen(node.left) && isTwo(node.right)) || (isTwo(node.left) && isLen(node.right));
  });

  const trimsIndex = (idxText) =>
    containsNode(owner.body, (node) => {
      if (!isTrimCall(node)) return false;
      const callee = unwrap(node.expression);
      const target =
        ts.isIdentifier(callee) && callee.text === "trimSpace"
          ? unwrap(node.arguments[0])
          : callee && (ts.isPropertyAccessExpression(callee) || ts.isPropertyAccessChain?.(callee))
            ? unwrap(callee.expression)
            : null;
      if (!target || (!ts.isElementAccessExpression(target) && !ts.isElementAccessChain?.(target))) return false;
      const arr = unwrap(target.expression);
      const arg = unwrap(target.argumentExpression);
      return Boolean(arr && ts.isIdentifier(arr) && arr.text === varName && arg && ts.isNumericLiteral(arg) && arg.text === idxText);
    });

  return checksExactLength && trimsIndex("0") && trimsIndex("1");
}

function checkSplitCsv(source) {
  const sf = ts.createSourceFile(`/${SPACE_FILE}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  let fn = null;
  const find = (node) => {
    if (ts.isFunctionDeclaration(node) && node.name?.text === "splitCsv" && isExported(node)) fn = node;
    ts.forEachChild(node, find);
  };
  find(sf);
  if (!fn || !fn.body) {
    problems.push("missing exported splitCsv function");
    return problems;
  }
  const splitCalls = [];
  const collectSplits = (node) => {
    if (isCommaSplitCall(node)) splitCalls.push(node);
    ts.forEachChild(node, collectSplits);
  };
  collectSplits(fn.body);
  if (splitCalls.length === 0) {
    problems.push("splitCsv must split on ','");
    return problems;
  }
  for (const splitCall of splitCalls) {
    const { hasTrim, hasFilter } = isArrayChainTrimAndFilter(splitCall);
    if (!hasTrim) problems.push("splitCsv must trim items with trimSpace or .trim()");
    if (!hasFilter) problems.push("splitCsv must filter empty items after trimming");
  }
  return problems;
}

function isEmptyCheckFor(node, name) {
  if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.ExclamationToken) {
    const operand = unwrap(node.operand);
    return Boolean(operand && ts.isIdentifier(operand) && operand.text === name);
  }
  if (ts.isBinaryExpression(node)) {
    const op = node.operatorToken.kind;
    if (
      op === ts.SyntaxKind.EqualsEqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsEqualsToken ||
      op === ts.SyntaxKind.EqualsEqualsToken ||
      op === ts.SyntaxKind.ExclamationEqualsToken
    ) {
      const left = unwrap(node.left);
      const right = unwrap(node.right);
      return (
        (left && ts.isIdentifier(left) && left.text === name && stringText(right) === "") ||
        (right && ts.isIdentifier(right) && right.text === name && stringText(left) === "")
      );
    }
  }
  return false;
}

function isContinueOnEmpty(node, name) {
  return Boolean(
    ts.isIfStatement(node) &&
      isEmptyCheckFor(unwrap(node.expression), name) &&
      (ts.isContinueStatement(node.thenStatement) ||
        (ts.isBlock(node.thenStatement) && node.thenStatement.statements.some((stmt) => ts.isContinueStatement(stmt)))),
  );
}

function checkTraceCategories(source) {
  const sf = ts.createSourceFile(`/${TRACE_FILE}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  let traceConfigFn = null;
  let tracingFn = null;
  const find = (node) => {
    if (ts.isFunctionDeclaration(node) && node.name?.text === "traceConfig") traceConfigFn = node;
    if (ts.isFunctionDeclaration(node) && node.name?.text === "tracing") tracingFn = node;
    ts.forEachChild(node, find);
  };
  find(sf);

  if (!traceConfigFn || !traceConfigFn.body) {
    problems.push("missing traceConfig function");
  } else {
    const body = traceConfigFn.body;
    const trimsRaw = containsNode(body, (node) => isTrimCall(node) && !isTrimmedSliceOne(node));
    if (!trimsRaw) problems.push("traceConfig must trim each category");

    let emptyGuardName = null;
    containsNode(body, (node) => {
      if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer && isTrimCall(unwrap(node.initializer)) && !isTrimmedSliceOne(unwrap(node.initializer))) {
        emptyGuardName = node.name.text;
        return true;
      }
      return false;
    });
    const guardsEmpty = Boolean(emptyGuardName && containsNode(body, (node) => isContinueOnEmpty(node, emptyGuardName)));
    if (!guardsEmpty) problems.push("traceConfig must skip empty categories after trimming");

    const checksDash = containsNode(body, isStartsWithDash);
    if (!checksDash) problems.push("traceConfig must check leading '-'");

    let excludedName = null;
    containsNode(body, (node) => {
      if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer && isTrimmedSliceOne(node.initializer)) {
        excludedName = node.name.text;
        return true;
      }
      return false;
    });
    if (!excludedName) {
      problems.push("traceConfig must trim category.slice(1) before excluding");
    } else {
      const isTruthyCheck = (expr) => {
        const inner = unwrap(expr);
        if (inner && ts.isIdentifier(inner) && inner.text === excludedName) return true;
        if (inner && ts.isBinaryExpression(inner)) {
          const op = inner.operatorToken.kind;
          if (op === ts.SyntaxKind.ExclamationEqualsEqualsToken || op === ts.SyntaxKind.ExclamationEqualsToken) {
            return (
              (ts.isIdentifier(unwrap(inner.left)) && unwrap(inner.left).text === excludedName && stringText(inner.right) === "") ||
              (ts.isIdentifier(unwrap(inner.right)) && unwrap(inner.right).text === excludedName && stringText(inner.left) === "")
            );
          }
          if (op === ts.SyntaxKind.GreaterThanToken) {
            const left = unwrap(inner.left);
            const right = unwrap(inner.right);
            return Boolean(
              left &&
                ts.isPropertyAccessExpression(left) &&
                left.name.text === "length" &&
                ts.isIdentifier(unwrap(left.expression)) &&
                unwrap(left.expression).text === excludedName &&
                right &&
                ts.isNumericLiteral(right) &&
                right.text === "0",
            );
          }
        }
        return false;
      };
      const isNotStarCheck = (expr) => {
        const inner = unwrap(expr);
        if (!inner || !ts.isBinaryExpression(inner)) return false;
        const op = inner.operatorToken.kind;
        if (op !== ts.SyntaxKind.ExclamationEqualsEqualsToken && op !== ts.SyntaxKind.ExclamationEqualsToken) return false;
        return (
          (ts.isIdentifier(unwrap(inner.left)) && unwrap(inner.left).text === excludedName && stringText(inner.right) === "*") ||
          (ts.isIdentifier(unwrap(inner.right)) && unwrap(inner.right).text === excludedName && stringText(inner.left) === "*")
        );
      };
      const guardsExcluded = containsNode(body, (node) => {
        if (!ts.isIfStatement(node)) return false;
        const terms = collectAndTerms(node.expression);
        const checksNonEmpty = terms.some(isTruthyCheck);
        const checksStar = terms.some(isNotStarCheck);
        const pushesExcluded = containsNode(node.thenStatement, (inner) => {
          if (!ts.isCallExpression(inner)) return false;
          const callee = unwrap(inner.expression);
          return Boolean(
            callee &&
              ts.isPropertyAccessExpression(callee) &&
              callee.name.text === "push" &&
              unwrap(callee.expression) &&
              ts.isIdentifier(unwrap(callee.expression)) &&
              unwrap(callee.expression).text === "excludedCategories" &&
              inner.arguments.length === 1 &&
              ts.isIdentifier(unwrap(inner.arguments[0])) &&
              unwrap(inner.arguments[0]).text === excludedName,
          );
        });
        return checksNonEmpty && checksStar && pushesExcluded;
      });
      if (!guardsExcluded) problems.push("traceConfig must reject empty and '*' excluded categories");
    }
  }

  if (!tracingFn || !tracingFn.body) {
    problems.push("missing tracing function");
  } else {
    const body = tracingFn.body;
    if (containsNode(body, isCommaSplitCall)) problems.push("tracing must not call raw .split(',') on --categories");
    const usesSplitCsv = containsNode(body, (node) => {
      if (!ts.isCallExpression(node)) return false;
      const callee = unwrap(node.expression);
      return Boolean(callee && ts.isIdentifier(callee) && callee.text === "splitCsv");
    });
    if (!usesSplitCsv) problems.push("tracing must parse --categories with splitCsv");
    const filtersLoneDash = containsNode(body, (node) => {
      if (!ts.isBinaryExpression(node) || node.operatorToken.kind !== ts.SyntaxKind.BarBarToken) return false;
      const leftChecksDash = containsNode(node.left, isStartsWithDash);
      const rightChecksEmpty = containsNode(node.right, (inner) => {
        if (!ts.isBinaryExpression(inner)) return false;
        const op = inner.operatorToken.kind;
        if (op !== ts.SyntaxKind.ExclamationEqualsEqualsToken && op !== ts.SyntaxKind.ExclamationEqualsToken) return false;
        return (
          (isTrimmedSliceOne(inner.left) && stringText(inner.right) === "") ||
          (isTrimmedSliceOne(inner.right) && stringText(inner.left) === "")
        );
      });
      return leftChecksDash && rightChecksEmpty;
    });
    if (!filtersLoneDash) problems.push("tracing must drop lone '-' categories after trimming before defaulting");
    const fallsBackToDefault = containsNode(body, (node) => {
      if (!ts.isConditionalExpression(node)) return false;
      const fallback = unwrap(node.whenFalse);
      return Boolean(fallback && ts.isIdentifier(fallback) && fallback.text === "DEFAULT_CATEGORIES");
    });
    if (!fallsBackToDefault) problems.push("tracing must fall back to DEFAULT_CATEGORIES when no categories remain");
  }

  return problems;
}

function checkEnableConsumer(source) {
  const sf = ts.createSourceFile(`/${SETUP_FILE}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  let fn = null;
  const find = (node) => {
    if (ts.isFunctionDeclaration(node) && node.name?.text === "applyOpenOptions") fn = node;
    ts.forEachChild(node, find);
  };
  find(sf);
  if (!fn || !fn.body) {
    problems.push("missing applyOpenOptions function");
    return problems;
  }
  const body = fn.body;
  let trimmedName = null;
  containsNode(body, (node) => {
    if (ts.isVariableDeclaration(node) && ts.isIdentifier(node.name) && node.initializer && isTrimCall(unwrap(node.initializer))) {
      trimmedName = node.name.text;
      return true;
    }
    return false;
  });
  if (!trimmedName) {
    problems.push("applyOpenOptions must trim each --enable feature");
    return problems;
  }
  const skipsEmpty = containsNode(body, (node) => isContinueOnEmpty(node, trimmedName));
  if (!skipsEmpty) problems.push("applyOpenOptions must skip empty --enable features after trimming");
  return problems;
}

function checkCommaSplits(file, source, allowlist = NON_OPTION_OR_WIRE_SPLITS, seenAllowlist = new Set()) {
  const sf = ts.createSourceFile(`/${file}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  const visit = (node) => {
    if (isCommaSplitCall(node)) {
      const fnName = outerFunctionName(node);
      const anchor = `${file}#${fnName}`;
      if (anchor === SPLIT_CSV_ANCHOR) {
        ts.forEachChild(node, visit);
        return;
      }
      if (allowlist.has(anchor)) {
        seenAllowlist.add(anchor);
        ts.forEachChild(node, visit);
        return;
      }
      const { hasTrim, hasFilter, terminal } = isArrayChainTrimAndFilter(node);
      if (hasTrim && hasFilter) {
        ts.forEachChild(node, visit);
        return;
      }
      const decl = terminal.parent;
      if (decl && ts.isVariableDeclaration(decl) && decl.initializer === terminal && ts.isIdentifier(decl.name)) {
        const owner = enclosingNamedOwner(node) ?? enclosingFunction(node);
        if (isValidatedLocalSplit(decl.name.text, hasTrim, owner)) {
          ts.forEachChild(node, visit);
          return;
        }
      }
      const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
      problems.push(`${file}:${line} (${fnName}): raw .split(",") must use splitCsv(...) or trim and drop/validate empty entries`);
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return problems;
}

function tsFilesUnder(relDir) {
  const abs = join(root, relDir);
  const out = [];
  for (const name of readdirSync(abs)) {
    const rel = `${relDir}/${name}`;
    const full = join(root, rel);
    if (statSync(full).isDirectory()) out.push(...tsFilesUnder(rel));
    else if (name.endsWith(".ts") && !name.endsWith(".test.ts")) out.push(rel);
  }
  return out.sort();
}

test("CLI comma-separated option parsers trim whitespace, drop empty items, and ignore lone dashes (#20587)", () => {
  assert.deepEqual(checkSplitCsv(read(SPACE_FILE)), []);
  assert.deepEqual(checkTraceCategories(read(TRACE_FILE)), []);
  assert.deepEqual(checkEnableConsumer(read(SETUP_FILE)), []);

  const seenAllowlist = new Set();
  const problems = [];
  for (const file of tsFilesUnder(CLI_SRC_DIR)) {
    problems.push(...checkCommaSplits(file, read(file), NON_OPTION_OR_WIRE_SPLITS, seenAllowlist));
  }
  assert.deepEqual(problems, []);
  const stale = [...NON_OPTION_OR_WIRE_SPLITS].filter((anchor) => !seenAllowlist.has(anchor)).sort();
  assert.deepEqual(stale, [], "remove stale entries from NON_OPTION_OR_WIRE_SPLITS");
});

test("CLI comma-separated option invariant rejects regressions and allows valid idioms", () => {
  const space = read(SPACE_FILE);
  const trace = read(TRACE_FILE);
  const setup = read(SETUP_FILE);

  const spaceMutations = [
    ["return text.split(\",\").map((item) => trimSpace(item)).filter(Boolean);", "return text.split(\",\").filter(Boolean);"],
    ["return text.split(\",\").map((item) => trimSpace(item)).filter(Boolean);", "return text.split(\",\").map((item) => trimSpace(item));"],
    ["return text.split(\",\").map((item) => trimSpace(item)).filter(Boolean);", "return text.split(\",\").map((item) => trimSpace(item)).filter(() => true);"],
    ["return text.split(\",\").map((item) => trimSpace(item)).filter(Boolean);", "return text.split(\",\").filter(Boolean).map((item) => trimSpace(item));"],
    ["return text.split(\",\").map((item) => trimSpace(item)).filter(Boolean);", "return text.split(\",\").map((item) => trimSpace(item)).filter((item) => item !== \"\" || true);"],
  ];
  for (const [target, replacement] of spaceMutations) {
    assert.ok(space.includes(target), `expected target in ${SPACE_FILE}: ${target}`);
    assert.ok(checkSplitCsv(space.replace(target, replacement)).length > 0, replacement);
  }

  const traceMutations = [
    [
      "    const given = typeof options[\"categories\"] === \"string\"\n      ? splitCsv(options[\"categories\"]).filter((category) => !category.startsWith(\"-\") || trimSpace(category.slice(1)) !== \"\")\n      : [];\n    const categories = given.length > 0 ? given : DEFAULT_CATEGORIES;",
      "    const categories = options[\"categories\"] ? (options[\"categories\"] as string).split(\",\") : DEFAULT_CATEGORIES;",
    ],
    [
      ".filter((category) => !category.startsWith(\"-\") || trimSpace(category.slice(1)) !== \"\")",
      "",
    ],
    [
      "const excluded = trimSpace(category.slice(1));\n      if (excluded && excluded !== \"*\") excludedCategories.push(excluded);",
      "const excluded = category.slice(1);\n      if (excluded && excluded !== \"*\") excludedCategories.push(excluded);",
    ],
    [
      "if (excluded && excluded !== \"*\") excludedCategories.push(excluded);",
      "if (excluded !== \"*\") excludedCategories.push(excluded);",
    ],
  ];
  for (const [target, replacement] of traceMutations) {
    assert.ok(trace.includes(target), `expected target in ${TRACE_FILE}: ${target}`);
    assert.ok(checkTraceCategories(trace.replace(target, replacement)).length > 0, replacement || "removed lone-dash filter");
  }

  const setupMutations = [
    ["const feature = trimSpace(raw);", "const feature = raw;"],
    ["if (!feature) continue;", ""],
  ];
  for (const [target, replacement] of setupMutations) {
    assert.ok(setup.includes(target), `expected target in ${SETUP_FILE}: ${target}`);
    assert.ok(checkEnableConsumer(setup.replace(target, replacement)).length > 0, replacement || "removed empty check");
  }

  for (const bad of [
    "function f(raw: string) { return raw.split(\",\"); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => trimSpace(x)); }",
    "function f(raw: string) { return raw.split(\",\").filter(Boolean); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter(() => true); }",
    "function f(raw: string) { return raw.split(\",\").filter(Boolean).map((x) => x.trim()); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter((x) => x !== \"\" || true); }",
  ]) {
    assert.ok(checkCommaSplits("sample.ts", bad, new Set()).length > 0, bad);
  }

  for (const good of [
    "function f(raw: string) { return splitCsv(raw); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => trimSpace(x)).filter(Boolean); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter((x) => x !== \"\"); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter((x) => x.length > 0); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter((x) => Boolean(x)); }",
    "function f(raw: string) { return raw.split(\",\").map((x) => x.trim()).filter((x) => { return !!x && x !== \"-\"; }); }",
  ]) {
    assert.deepEqual(checkCommaSplits("sample.ts", good, new Set()), [], good);
  }
});
