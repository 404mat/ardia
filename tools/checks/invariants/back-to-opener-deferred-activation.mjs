import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { extname, join } from "node:path";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";

const PATCH_NAME = "chromium-back-to-opener-deferred-activation.patch";
const ENGINE_SOURCE_ROOTS = [
  "engine/chromium/src",
  "engine/core/src",
  "engine/desktop/src",
  "engine/linux/src",
  "engine/windows/src",
];
const SOURCE_EXTENSIONS = new Set([".cc", ".mm", ".h"]);
const TAB_STRIP_MUTATORS =
  /\b(ActivateTab|ActivateTabAt|CloseWebContents|CloseWebContentsAt|CloseAllTabs|DetachAndDeleteWebContentsAt|DetachTabWithReasonAt|DetachWebContentsAt|MoveWebContentsAt|AddTab|InsertWebContentsAt|SetTabPinned)\s*\(/;

function collectSources(dir, out) {
  let entries;
  try {
    entries = readdirSync(dir);
  } catch {
    return;
  }
  for (const name of entries) {
    if (name === "tests") continue;
    const full = join(dir, name);
    const stat = statSync(full);
    if (stat.isDirectory()) {
      collectSources(full, out);
    } else if (SOURCE_EXTENSIONS.has(extname(name))) {
      out.push(full);
    }
  }
}

function skipCommentOrString(text, i) {
  const ch = text[i];
  const next = text[i + 1];
  if (ch === "/" && next === "/") {
    let j = i + 2;
    while (j < text.length && text[j] !== "\n") j += 1;
    return j;
  }
  if (ch === "/" && next === "*") {
    let j = i + 2;
    while (j < text.length && !(text[j] === "*" && text[j + 1] === "/")) j += 1;
    return Math.min(text.length, j + 2);
  }
  if (ch === '"' || ch === "'") {
    let j = i + 1;
    while (j < text.length) {
      if (text[j] === "\\") {
        j += 2;
        continue;
      }
      if (text[j] === ch) {
        return j + 1;
      }
      j += 1;
    }
    return text.length;
  }
  return i;
}

function matchingDelim(text, openIndex, openChar, closeChar) {
  let depth = 0;
  let i = openIndex;
  while (i < text.length) {
    const skipped = skipCommentOrString(text, i);
    if (skipped !== i) {
      i = skipped;
      continue;
    }
    if (text[i] === openChar) depth += 1;
    else if (text[i] === closeChar) {
      depth -= 1;
      if (depth === 0) return i;
    }
    i += 1;
  }
  return -1;
}

function matchingBrace(text, openIndex) {
  return matchingDelim(text, openIndex, "{", "}");
}

function skipWhitespaceAndComments(text, i) {
  while (i < text.length) {
    if (/\s/.test(text[i])) {
      i += 1;
      continue;
    }
    const skipped = skipCommentOrString(text, i);
    if (skipped !== i) {
      i = skipped;
      continue;
    }
    break;
  }
  return i;
}

function skipLambdaHeader(text, openBracket) {
  const closeBracket = matchingDelim(text, openBracket, "[", "]");
  if (closeBracket < 0) return -1;
  let i = skipWhitespaceAndComments(text, closeBracket + 1);
  if (text[i] === "<") {
    const closeAngle = matchingDelim(text, i, "<", ">");
    if (closeAngle < 0) return -1;
    i = skipWhitespaceAndComments(text, closeAngle + 1);
  }
  if (text[i] === "(") {
    const closeParen = matchingDelim(text, i, "(", ")");
    if (closeParen < 0) return -1;
    i = skipWhitespaceAndComments(text, closeParen + 1);
  }
  while (i < text.length) {
    if (text[i] === "[" && text[i + 1] === "[") {
      const closeAttr = matchingDelim(text, i, "[", "]");
      if (closeAttr < 0) return -1;
      i = skipWhitespaceAndComments(text, closeAttr + 1);
      continue;
    }
    const word = /^(mutable|constexpr|consteval|static|noexcept)\b/.exec(text.slice(i));
    if (word) {
      i = skipWhitespaceAndComments(text, i + word[0].length);
      if (word[1] === "noexcept" && text[i] === "(") {
        const closeNoexcept = matchingDelim(text, i, "(", ")");
        if (closeNoexcept < 0) return -1;
        i = skipWhitespaceAndComments(text, closeNoexcept + 1);
      }
      continue;
    }
    if (text[i] === "-" && text[i + 1] === ">") {
      i = skipWhitespaceAndComments(text, i + 2);
      let angleDepth = 0;
      let parenDepth = 0;
      let bracketDepth = 0;
      while (i < text.length) {
        const skipped = skipCommentOrString(text, i);
        if (skipped !== i) {
          i = skipped;
          continue;
        }
        const ch = text[i];
        if (ch === "<") angleDepth += 1;
        else if (ch === ">" && angleDepth > 0) angleDepth -= 1;
        else if (ch === "(") parenDepth += 1;
        else if (ch === ")") {
          if (parenDepth === 0) break;
          parenDepth -= 1;
        } else if (ch === "[") bracketDepth += 1;
        else if (ch === "]" && bracketDepth > 0) bracketDepth -= 1;
        else if (angleDepth === 0 && parenDepth === 0 && bracketDepth === 0) {
          if (ch === "{" || ch === "," || ch === ";") break;
        }
        i += 1;
      }
      break;
    }
    break;
  }
  return text[i] === "{" ? i : -1;
}

function isImmediatelyInvoked(args, lambdaStart, bodyClose) {
  let after = skipWhitespaceAndComments(args, bodyClose + 1);
  if (args[after] === "(") return true;
  let before = lambdaStart - 1;
  while (before >= 0 && args[after] === ")") {
    while (before >= 0 && /\s/.test(args[before])) before -= 1;
    if (before < 0 || args[before] !== "(") break;
    const beforeOpen = before - 1;
    if (beforeOpen >= 0 && /[A-Za-z0-9_$]/.test(args[beforeOpen])) break;
    before -= 1;
    after = skipWhitespaceAndComments(args, after + 1);
    if (args[after] === "(") return true;
  }
  return false;
}

function stripDeferredLambdaBodies(args) {
  let out = "";
  let i = 0;
  while (i < args.length) {
    const skipped = skipCommentOrString(args, i);
    if (skipped !== i) {
      out += args.slice(i, skipped);
      i = skipped;
      continue;
    }
    if (args[i] === "[") {
      const prev = i > 0 ? args[i - 1] : "";
      if (prev !== "[") {
        const bodyOpen = skipLambdaHeader(args, i);
        if (bodyOpen >= 0) {
          const bodyClose = matchingBrace(args, bodyOpen);
          if (bodyClose >= 0) {
            out += isImmediatelyInvoked(args, i, bodyClose)
              ? args.slice(i, bodyClose + 1)
              : args.slice(i, bodyOpen) + "{}";
            i = bodyClose + 1;
            continue;
          }
        }
      }
    }
    out += args[i];
    i += 1;
  }
  return out;
}

function stripPostTaskLambdas(body) {
  let out = "";
  let cursor = 0;
  const postTaskCall = /\bPost(?:Delayed)?Task\s*\(/g;
  while (true) {
    postTaskCall.lastIndex = cursor;
    const match = postTaskCall.exec(body);
    if (!match) {
      out += body.slice(cursor);
      break;
    }
    const openParen = match.index + match[0].length - 1;
    const closeParen = matchingDelim(body, openParen, "(", ")");
    if (closeParen < 0) {
      out += body.slice(cursor);
      break;
    }
    out += body.slice(cursor, openParen + 1);
    out += stripDeferredLambdaBodies(body.slice(openParen + 1, closeParen));
    out += ")";
    cursor = closeParen + 1;
  }
  return out;
}

function findViolations(text, label) {
  const violations = [];
  const pattern = /\bWebContentsDestroyed\s*\([^)]*\)[^{;]*\{/g;
  while (true) {
    const match = pattern.exec(text);
    if (!match) break;
    const open = text.indexOf("{", match.index);
    const close = matchingBrace(text, open);
    if (close < 0) break;
    const body = stripPostTaskLambdas(text.slice(open, close + 1));
    const hit = body.match(TAB_STRIP_MUTATORS);
    if (hit) {
      violations.push(`${label}: calls ${hit[1]} synchronously in WebContentsDestroyed`);
    }
    pattern.lastIndex = close + 1;
  }
  return violations;
}

test("back_to_opener defers opener activation outside TabStripModel reentrancy (#20226)", () => {
  assert.match(read("engine/patches/series"), new RegExp(`^chromium ${PATCH_NAME}$`, "m"));
  assert.ok(read("engine/windows/accepted-patches.txt").split("\n").includes(PATCH_NAME));

  const added = read(`engine/patches/${PATCH_NAME}`)
    .split("\n")
    .filter((line) => /^\+(?!\+\+ )/.test(line))
    .map((line) => line.slice(1))
    .join("\n");

  const helperStart = added.indexOf("class PendingOpenerActivation : public TabStripModelObserver");
  const observerStart = added.indexOf("if (!opener_web_contents || opener_web_contents->IsBeingDestroyed()) {");
  assert.ok(helperStart >= 0 && observerStart > helperStart);

  const helper = added.slice(helperStart, observerStart);
  const observer = added.slice(observerStart);

  assert.match(helper, /opener_strip->AddObserver\(this\);/);
  assert.match(helper, /TabStripModelObserver::StopObservingAll\(this\);/);
  assert.match(helper, /OnTabStripModelChanged\(/);
  assert.match(helper, /active_tab_changed\(\)/);
  assert.match(helper, /selection_changed_\s*=\s*true;/);
  assert.match(helper, /if \(selection_changed_\)/);
  assert.match(helper, /IsBeingDestroyed\(\)/);
  assert.match(helper, /closing_all\(\)/);
  assert.match(helper, /ContainsIndex\(/);
  assert.match(helper, /GetActiveWebContents\(\)/);
  assert.match(helper, /active_index\(\)\s*!=\s*opener_index/);

  assert.match(observer, /SequencedTaskRunner::HasCurrentDefault\(\)/);
  assert.match(observer, /SequencedTaskRunner::GetCurrentDefault\(\)->PostTask\(/);
  assert.match(observer, /&PendingOpenerActivation::Run/);
  assert.doesNotMatch(observer, /\bActivateTab(?:At)?\s*\(/);
});

test("stripPostTaskLambdas preserves synchronous arguments and only strips deferred lambda bodies (#20226)", () => {
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostTask(FROM_HERE, base::BindOnce(&Consume, strip->DetachWebContentsAt(index))); }",
      "sync-arg.cc",
    ),
    ["sync-arg.cc: calls DetachWebContentsAt synchronously in WebContentsDestroyed"],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostDelayedTask(FROM_HERE, base::BindOnce([x = strip->DetachWebContentsAt(index)]() { Use(x); }), delay); }",
      "sync-capture.cc",
    ),
    ["sync-capture.cc: calls DetachWebContentsAt synchronously in WebContentsDestroyed"],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostTask(FROM_HERE, [strip] { strip->ActivateTabAt(0); return base::DoNothing(); }()); }",
      "sync-iife.cc",
    ),
    ["sync-iife.cc: calls ActivateTabAt synchronously in WebContentsDestroyed"],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostTask(FROM_HERE, ([strip] { strip->ActivateTabAt(0); return base::DoNothing(); })()); }",
      "sync-paren-iife.cc",
    ),
    ["sync-paren-iife.cc: calls ActivateTabAt synchronously in WebContentsDestroyed"],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { strip->ActivateTabAt(0); }",
      "direct.cc",
    ),
    ["direct.cc: calls ActivateTabAt synchronously in WebContentsDestroyed"],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostTask(FROM_HERE, base::BindOnce([](TabStripModel* s) { s->ActivateTabAt(0); }, strip)); }",
      "deferred-lambda.cc",
    ),
    [],
  );
  assert.deepEqual(
    findViolations(
      "void Obs::WebContentsDestroyed() { runner->PostDelayedTask(FROM_HERE, base::BindOnce([](TabStripModel* s) mutable -> void { s->CloseAllTabs(); }, strip), delay); }",
      "deferred-delayed-lambda.cc",
    ),
    [],
  );
});

test("no WebContentsDestroyed override in engine sources mutates TabStripModel synchronously (#20226)", () => {
  const files = [];
  for (const rel of ENGINE_SOURCE_ROOTS) {
    collectSources(join(root, rel), files);
  }
  const violations = [];
  for (const file of files) {
    violations.push(...findViolations(readFileSync(file, "utf8"), file.slice(root.length + 1)));
  }
  assert.deepEqual(violations, []);
});
