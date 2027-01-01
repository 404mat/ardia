import assert from "node:assert/strict";
import { readdirSync, statSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";
import { requirePackage } from "../../../scripts/lib/packages.cjs";

const ts = requirePackage("typescript");

const CLI_SRC_DIR = "plugins/cli/ts/src";
const EXTRACT_FILE = "plugins/cli/ts/src/browse/commands/extract.ts";
const PAGES_FILE = "plugins/cli/ts/src/browse/read/pages.ts";
const SCROLL_FILE = "plugins/cli/ts/src/browse/read/scroll.ts";

const ASSIGNMENT_OPS = new Set([
  ts.SyntaxKind.EqualsToken,
  ts.SyntaxKind.PlusEqualsToken,
  ts.SyntaxKind.MinusEqualsToken,
  ts.SyntaxKind.AsteriskEqualsToken,
  ts.SyntaxKind.SlashEqualsToken,
  ts.SyntaxKind.PercentEqualsToken,
  ts.SyntaxKind.AsteriskAsteriskEqualsToken,
  ts.SyntaxKind.LessThanLessThanEqualsToken,
  ts.SyntaxKind.GreaterThanGreaterThanEqualsToken,
  ts.SyntaxKind.GreaterThanGreaterThanGreaterThanEqualsToken,
  ts.SyntaxKind.AmpersandEqualsToken,
  ts.SyntaxKind.BarEqualsToken,
  ts.SyntaxKind.CaretEqualsToken,
  ts.SyntaxKind.AmpersandAmpersandEqualsToken,
  ts.SyntaxKind.BarBarEqualsToken,
  ts.SyntaxKind.QuestionQuestionEqualsToken,
]);

function unwrapParens(node) {
  let current = node;
  while (current && ts.isParenthesizedExpression(current)) {
    current = current.expression;
  }
  return current;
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
  if ((ts.isFunctionDeclaration(node) || ts.isFunctionExpression(node) || ts.isMethodDeclaration(node)) && node.name && ts.isIdentifier(node.name)) {
    return node.name.text;
  }
  if (node.parent && ts.isVariableDeclaration(node.parent) && ts.isIdentifier(node.parent.name)) {
    return node.parent.name.text;
  }
  return null;
}

function isCapConstant(node) {
  const expr = unwrapParens(node);
  return Boolean(
    expr &&
      ts.isIdentifier(expr) &&
      /^[A-Z][A-Z0-9_]*$/.test(expr.text) &&
      /(?:^|_)(?:MAX|LIMIT)(?:_|$)/.test(expr.text),
  );
}

function isMathMinCall(node) {
  const expr = unwrap(node);
  if (!expr || !ts.isCallExpression(expr)) return false;
  const callee = unwrap(expr.expression);
  if (!callee) return false;
  if (ts.isPropertyAccessExpression(callee)) {
    const target = unwrap(callee.expression);
    return Boolean(target && ts.isIdentifier(target) && target.text === "Math" && callee.name.text === "min");
  }
  if (ts.isElementAccessExpression(callee)) {
    const target = unwrap(callee.expression);
    const key = unwrap(callee.argumentExpression);
    return Boolean(
      target &&
        ts.isIdentifier(target) &&
        target.text === "Math" &&
        key &&
        (ts.isStringLiteral(key) || ts.isNoSubstitutionTemplateLiteral(key)) &&
        key.text === "min",
    );
  }
  return false;
}

function containsMathMin(node) {
  let found = false;
  const visit = (current) => {
    if (found) return;
    if (isMathMinCall(current)) {
      found = true;
      return;
    }
    ts.forEachChild(current, visit);
  };
  visit(node);
  return found;
}

const CURRENT_COUNT_NAME = /^(?:shown|limit|count|length|size|total)$|(?:Shown|Limit|Count|Length|Size|Total)$|^(?:shown|limit|count)[A-Z]/;

function isDirectReference(node) {
  const expr = unwrapParens(node);
  if (!expr) return false;
  if (ts.isIdentifier(expr)) return true;
  if (ts.isPropertyAccessExpression(expr)) {
    const base = unwrapParens(expr.expression);
    return Boolean(base && (base.kind === ts.SyntaxKind.ThisKeyword || isDirectReference(base)));
  }
  return false;
}

function referenceLeafName(node) {
  const expr = unwrapParens(node);
  if (!expr) return null;
  if (ts.isIdentifier(expr)) return expr.text;
  if (ts.isPropertyAccessExpression(expr)) return isDirectReference(expr.expression) || unwrapParens(expr.expression)?.kind === ts.SyntaxKind.ThisKeyword ? expr.name.text : null;
  return null;
}

function isCurrentCountName(name) {
  return CURRENT_COUNT_NAME.test(name);
}

function containsFlagIdentifier(node) {
  let found = false;
  const visit = (current) => {
    if (found) return;
    if (ts.isIdentifier(current) && /flag/i.test(current.text)) {
      found = true;
      return;
    }
    ts.forEachChild(current, visit);
  };
  visit(node);
  return found;
}

function collectCappedVars(fnNode) {
  const reassigned = new Set();
  const capped = new Set();
  if (!fnNode?.body) return capped;

  const findReassigned = (node) => {
    if (isFunctionNode(node) && node !== fnNode) return;
    if (ts.isBinaryExpression(node) && ASSIGNMENT_OPS.has(node.operatorToken.kind)) {
      const left = unwrap(node.left);
      if (left && ts.isIdentifier(left)) reassigned.add(left.text);
    } else if (
      (ts.isPrefixUnaryExpression(node) || ts.isPostfixUnaryExpression(node)) &&
      (node.operator === ts.SyntaxKind.PlusPlusToken || node.operator === ts.SyntaxKind.MinusMinusToken)
    ) {
      const operand = unwrap(node.operand);
      if (operand && ts.isIdentifier(operand)) reassigned.add(operand.text);
    }
    ts.forEachChild(node, findReassigned);
  };
  findReassigned(fnNode.body);

  const findDecls = (node) => {
    if (isFunctionNode(node) && node !== fnNode) return;
    if (ts.isVariableDeclarationList(node)) {
      const isConst = Boolean(node.flags & ts.NodeFlags.Const);
      const isLet = Boolean(node.flags & ts.NodeFlags.Let);
      if (isConst || isLet) {
        for (const decl of node.declarations) {
          if (!ts.isIdentifier(decl.name) || !decl.initializer) continue;
          if (!isConst && reassigned.has(decl.name.text)) continue;
          const init = unwrap(decl.initializer);
          if (init && isMathMinCall(init) && init.arguments.some(isCapConstant)) {
            capped.add(decl.name.text);
          }
        }
      }
    }
    ts.forEachChild(node, findDecls);
  };
  findDecls(fnNode.body);
  return capped;
}

function alwaysExits(stmt) {
  if (!stmt) return false;
  if (ts.isReturnStatement(stmt) || ts.isThrowStatement(stmt)) return true;
  if (ts.isBlock(stmt)) return stmt.statements.some(alwaysExits);
  return false;
}

function isValidCapGuard(expr, wantTrue, cappedVars) {
  const node = unwrap(expr);
  if (!node) return false;
  if (ts.isPrefixUnaryExpression(node) && node.operator === ts.SyntaxKind.ExclamationToken) {
    return isValidCapGuard(node.operand, !wantTrue, cappedVars);
  }
  if (ts.isBinaryExpression(node)) {
    const op = node.operatorToken.kind;
    if (op === ts.SyntaxKind.AmpersandAmpersandToken) {
      return wantTrue && (isValidCapGuard(node.left, true, cappedVars) || isValidCapGuard(node.right, true, cappedVars));
    }
    if (op === ts.SyntaxKind.BarBarToken) {
      return !wantTrue && (isValidCapGuard(node.left, false, cappedVars) || isValidCapGuard(node.right, false, cappedVars));
    }
    const isUpperBound = (part) => {
      const inner = unwrapParens(part);
      return Boolean(inner && (isCapConstant(inner) || (ts.isIdentifier(inner) && cappedVars.has(inner.text))));
    };
    const isCurrentExpr = (part) => {
      if (isUpperBound(part) || !isDirectReference(part)) return false;
      const leaf = referenceLeafName(part);
      return leaf !== null && isCurrentCountName(leaf);
    };
    if (wantTrue) {
      if (op === ts.SyntaxKind.LessThanToken) return isCurrentExpr(node.left) && isUpperBound(node.right);
      if (op === ts.SyntaxKind.GreaterThanToken) return isUpperBound(node.left) && isCurrentExpr(node.right);
    } else {
      if (op === ts.SyntaxKind.GreaterThanEqualsToken) return isCurrentExpr(node.left) && isUpperBound(node.right);
      if (op === ts.SyntaxKind.LessThanEqualsToken) return isUpperBound(node.left) && isCurrentExpr(node.right);
    }
  }
  return false;
}

function isWithin(node, ancestor) {
  let current = node;
  while (current) {
    if (current === ancestor) return true;
    current = current.parent;
  }
  return false;
}

function hasCapGuard(hintNode, fnNode, cappedVars) {
  let child = hintNode;
  let current = hintNode.parent;
  while (current && current !== fnNode) {
    if (ts.isConditionalExpression(current)) {
      if (child === current.whenTrue && isValidCapGuard(current.condition, true, cappedVars)) return true;
      if (child === current.whenFalse && isValidCapGuard(current.condition, false, cappedVars)) return true;
    } else if (ts.isBinaryExpression(current)) {
      const op = current.operatorToken.kind;
      if (op === ts.SyntaxKind.AmpersandAmpersandToken && child === current.right && isValidCapGuard(current.left, true, cappedVars)) return true;
      if (op === ts.SyntaxKind.BarBarToken && child === current.right && isValidCapGuard(current.left, false, cappedVars)) return true;
    } else if (ts.isIfStatement(current)) {
      if (child === current.thenStatement && isValidCapGuard(current.expression, true, cappedVars)) return true;
      if (child === current.elseStatement && isValidCapGuard(current.expression, false, cappedVars)) return true;
    } else if (ts.isBlock(current)) {
      const index = current.statements.findIndex((stmt) => isWithin(hintNode, stmt));
      for (let i = 0; i < index; i += 1) {
        const prev = current.statements[i];
        if (ts.isIfStatement(prev) && !prev.elseStatement && alwaysExits(prev.thenStatement)) {
          if (isValidCapGuard(prev.expression, false, cappedVars)) return true;
        }
      }
    }
    child = current;
    current = current.parent;
  }
  return false;
}

function isLimitForMoreHint(node) {
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    return /\bfor more\b/i.test(node.text) && /--limit\b/i.test(node.text);
  }
  if (ts.isTemplateExpression(node)) {
    const staticText = [node.head.text, ...node.templateSpans.map((span) => span.literal.text)].join(" ");
    if (!/\bfor more\b/i.test(staticText)) return false;
    return /--limit\b/i.test(staticText) || node.templateSpans.some((span) => containsFlagIdentifier(span.expression));
  }
  return false;
}

function enclosingFunctionOf(node) {
  let current = node.parent;
  while (current) {
    if (isFunctionNode(current)) return current;
    current = current.parent;
  }
  return null;
}

function checkLimitHints(path, source) {
  const sf = ts.createSourceFile(`/${path}`, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TS);
  const problems = [];
  const checkedFunctions = new Set();

  const visit = (node) => {
    if (isLimitForMoreHint(node)) {
      const line = sf.getLineAndCharacterOfPosition(node.getStart(sf)).line + 1;
      const fnNode = enclosingFunctionOf(node);
      const fnName = functionNameOf(fnNode);
      if (fnName) checkedFunctions.add(fnName);

      if (ts.isTemplateExpression(node) && node.templateSpans.some((span) => containsMathMin(span.expression))) {
        problems.push(`${path}:${line}: inline Math.min inside --limit "for more" hint cannot be compared against the current count or limit`);
      } else {
        const cappedVars = collectCappedVars(fnNode);
        if (!fnNode || !hasCapGuard(node, fnNode, cappedVars)) {
          problems.push(`${path}:${line}: --limit "for more" hint must be strictly guarded against its cap`);
        }
      }
    }
    ts.forEachChild(node, visit);
  };
  visit(sf);
  return { problems, checkedFunctions };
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

test("CLI --limit 'for more' hints are strictly guarded against their caps (#20554)", () => {
  const files = tsFilesUnder(CLI_SRC_DIR);
  const problems = [];
  const seen = new Set();

  for (const file of files) {
    const result = checkLimitHints(file, read(file));
    problems.push(...result.problems);
    for (const name of result.checkedFunctions) seen.add(`${file}#${name}`);
  }

  assert.deepEqual(problems, []);
  for (const anchor of [
    `${EXTRACT_FILE}#rowsText`,
    `${PAGES_FILE}#limitNote`,
    `${SCROLL_FILE}#scrollSummary`,
  ]) {
    assert.ok(seen.has(anchor), `expected invariant to inspect ${anchor}`);
  }
});

test("CLI --limit cap-hint invariant rejects uncapped, inline Math.min, off-by-one, and inverted guards", () => {
  const extract = read(EXTRACT_FILE);
  const pages = read(PAGES_FILE);
  const scroll = read(SCROLL_FILE);

  const extractMutations = [
    [
      "  const next = Math.min(shown * 2, QUERY_MAX);\n  const hint = next > shown ? ` (--limit ${next} for more)` : \"\";\n  const head = more ? `${shown} rows for ${selector}, and more match${hint}:` : `${shown} row${shown === 1 ? \"\" : \"s\"} for ${selector}:`;",
      "  const head = more ? `${shown} rows for ${selector}, and more match (--limit ${Math.min(shown * 2, QUERY_MAX)} for more):` : `${shown} row${shown === 1 ? \"\" : \"s\"} for ${selector}:`;",
    ],
    ["next > shown ?", "next >= shown ?"],
    ["next > shown ?", "next > shown - 1 ?"],
    ["next > shown ?", "next + 1 > shown ?"],
    ["next > shown ?", "next > selector ?"],
    ["const next = Math.min(shown * 2, QUERY_MAX);", "const next = shown * 2;"],
    ["next > shown ?", "next > 0 ?"],
  ];
  for (const [target, replacement] of extractMutations) {
    assert.ok(extract.includes(target), `expected target in ${EXTRACT_FILE}: ${target}`);
    const mutated = extract.replace(target, replacement);
    assert.ok(checkLimitHints(EXTRACT_FILE, mutated).problems.length > 0, `expected failure for ${replacement}`);
  }

  const pagesMutations = [
    [
      "  const next = Math.min(found, MAX_LIMIT);\n  const hint = next > limit ? `; ${flagName} ${next} for more` : \"\";\n  return `[read the first ${limit} of ${found} pages${hint}]`;",
      "  return `[read the first ${limit} of ${found} pages; ${flagName} ${Math.min(found, MAX_LIMIT)} for more]`;",
    ],
    ["next > limit ?", "next >= limit ?"],
    ["next > limit ?", "next > limit - 1 ?"],
    ["next > limit ?", "next + 1 > limit ?"],
  ];
  for (const [target, replacement] of pagesMutations) {
    assert.ok(pages.includes(target), `expected target in ${PAGES_FILE}: ${target}`);
    const mutated = pages.replace(target, replacement);
    assert.ok(checkLimitHints(PAGES_FILE, mutated).problems.length > 0, `expected failure for ${replacement}`);
  }

  const scrollMutations = [
    [
      "  const limitHint = limit < SCROLL_ROWS_MAX ? \"; --limit <n> for more\" : \"\";\n  const reasons: Record<string, string> = {\n    end: \"scrolled to the end of the list\",\n    limit: `stopped at --limit ${limit}${limitHint}`,",
      "  const reasons: Record<string, string> = {\n    end: \"scrolled to the end of the list\",\n    limit: `stopped at --limit ${limit}; --limit <n> for more`,",
    ],
    ["limit < SCROLL_ROWS_MAX ?", "limit <= SCROLL_ROWS_MAX ?"],
    ["limit < SCROLL_ROWS_MAX ?", "limit > SCROLL_ROWS_MAX ?"],
    ["limit < SCROLL_ROWS_MAX ?", "limit < SCROLL_ROWS_MAX + 1 ?"],
    ["limit < SCROLL_ROWS_MAX ?", "limit - 1 < SCROLL_ROWS_MAX ?"],
  ];
  for (const [target, replacement] of scrollMutations) {
    assert.ok(scroll.includes(target), `expected target in ${SCROLL_FILE}: ${target}`);
    const mutated = scroll.replace(target, replacement);
    assert.ok(checkLimitHints(SCROLL_FILE, mutated).problems.length > 0, `expected failure for ${replacement}`);
  }

  const validIdioms = [
    "function rows(shown: number) { const next = Math.min(shown * 2, QUERY_MAX); return next <= shown ? \"\" : ` (--limit ${next} for more)`; }",
    "function summary(limit: number) { return SCROLL_ROWS_MAX > limit ? \"; --limit <n> for more\" : \"\"; }",
    "function hint(limit: number) { if (limit >= SCROLL_ROWS_MAX) return \"\"; return \"; --limit <n> for more\"; }",
    "function list(rows: unknown[]) { const next = Math.min(rows.length * 2, QUERY_MAX); return next > rows.length ? ` (--limit ${next} for more)` : \"\"; }",
  ];
  for (const snippet of validIdioms) {
    assert.deepEqual(checkLimitHints("sample.ts", snippet).problems, [], snippet);
  }
});
