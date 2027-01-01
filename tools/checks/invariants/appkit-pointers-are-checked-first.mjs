import assert from "node:assert/strict";
import { test } from "node:test";
import { files, functionBody, maskLiterals, production, read, rustFns } from "../../../scripts/lib/gpui-source.mjs";

const macos = "third_party/gpui/gpui_macos/src";
const popups = `${macos}/fast/popup_host`;
const sources = (dir) => files(dir, (path) => path.endsWith(".rs") && !path.endsWith("_tests.rs")).map((path) => [path, maskLiterals(production(read(path)))]);
const offenders = (dir, find) => sources(dir).flatMap(([path, code]) => find(code).map((found) => `${path}: ${found}`));

const windowsFromAddresses = (code) =>
  [...code.matchAll(/([\w.]+(?:\([^()]*\))?)\s+as\s+\*(?:mut|const)\s+(?:AnyObject|NSWindow)\b/g)]
    .filter(([, source]) => source !== "this" && source !== "AnyObject")
    .map(([cast]) => cast.replace(/\s+/g, " "));

const asyncBlocks = (body) =>
  [...body.matchAll(/\basync\s+move\s*\{/g)].map(({ index }) => {
    const open = body.indexOf("{", index);
    let at = open;
    for (let depth = 0; at < body.length; at++) {
      if (body[at] === "{") depth++;
      else if (body[at] === "}" && --depth === 0) break;
    }
    return { before: body.slice(0, index), block: body.slice(open, at + 1) };
  });

const pointersKeptForLater = (code) =>
  rustFns(code).flatMap(({ name, body }) =>
    [...body.slice(0, body.indexOf("{")).matchAll(/\b(\w+):\s*\*mut\s+AnyObject\b/g)].flatMap(([, pointer]) =>
      asyncBlocks(body)
        .filter(({ before, block }) => new RegExp(`\\b${pointer}\\b`).test(block) && !new RegExp(`\\blet\\s+${pointer}\\s*=\\s*${pointer}\\s+as\\s+usize;`).test(before))
        .map(() => `${name} keeps ${pointer}`),
    ),
  );

const enclosingHeaders = (body, at) => {
  const headers = [];
  for (let depth = 0; at-- > 0;) {
    if (body[at] === "}") depth++;
    else if (body[at] === "{" && depth-- === 0) {
      headers.push(/[^;{}]*$/.exec(body.slice(0, at))[0]);
      depth = 0;
    }
  }
  return headers;
};

const uncheckedOutPointers = (code) =>
  rustFns(code).flatMap(({ name, body }) =>
    [...body.slice(0, body.indexOf("{")).matchAll(/\b(\w+):\s*\*mut\s+NSRange\b/g)].flatMap(([, out]) => {
      const guard = new RegExp(`!\\s*${out}\\s*\\.is_null\\(\\)`);
      return [...body.matchAll(new RegExp(`\\b${out}\\s*\\.write(?:_\\w+)?\\(|\\*${out}\\s*=[^=]|\\bptr::write(?:_\\w+)?\\(\\s*${out}\\b`, "g"))]
        .filter(({ index }) => !enclosingHeaders(body, index).some((header) => guard.test(header) && !header.includes("||")))
        .map(() => `${name} writes ${out}`);
    }),
  );

const uncheckedRangeEnds = (code) =>
  [...code.matchAll(/\b(?:\w+\.)*(?:location|start)\s*\+\s*(?:\w+\.)*length\b|\b(?:\w+\.)*length\s*\+\s*(?:\w+\.)*(?:location|start)\b/g)].map(([sum]) => sum);

test("popup code messages a window only after finding it among the open ones (#20376)", () => {
  assert.deepEqual(offenders(popups, windowsFromAddresses), [], "get the window from open_window, which knows whether it closed");
  assert.deepEqual(offenders(popups, pointersKeptForLater), [], "keep the address for a later turn and look it up with open_window there");
  const host = production(read(`${popups}/mod.rs`));
  assert.match(functionBody(host, "open_window"), /HOSTS\.with_borrow\(\|hosts\| hosts\.get\(&parent\)/);
  assert.match(functionBody(host, "sync_visibility"), /^\{\s*let Some\(window\) = open_window\(parent\) else \{\s*return;\s*\};/);
  assert.match(functionBody(host, "parent_closing"), /HOSTS\.with_borrow_mut\(\|hosts\| hosts\.remove\(&parent\)\)/);
});

test("text input writes AppKit's optional range only when it was given one, and no range end overflows (#20376)", () => {
  assert.deepEqual(offenders(macos, uncheckedOutPointers), [], "AppKit may pass null for actualRange: check is_null() before writing");
  assert.deepEqual(offenders(macos, uncheckedRangeEnds), [], "AppKit may pass any location and length: use NSRange::to_range or checked_add");
});

test("the check for AppKit pointers sees each pattern it rejects", () => {
  for (const code of ["let window = parent as *mut AnyObject;", "press(host.parent as usize as *mut AnyObject);", "let window = key as *const NSWindow;"]) {
    assert.equal(windowsFromAddresses(code).length, 1, code);
  }
  assert.deepEqual(windowsFromAddresses("let view = this as *const AnyObject as *mut AnyObject;"), []);

  const later = (keep) => `fn tell(parent: *mut AnyObject) {\n${keep}    executor.spawn(async move { dispatch(parent) });\n}`;
  assert.deepEqual(pointersKeptForLater(later("")), ["tell keeps parent"]);
  assert.deepEqual(pointersKeptForLater(later("    let parent = parent as usize;\n")), []);
  assert.deepEqual(pointersKeptForLater("fn watch(parent: *mut AnyObject) {\n    let key = parent as usize;\n    spawn(async move { sync(key) });\n    observe(parent);\n}"), []);

  const out = (guard, write) => `fn report(out: *mut NSRange) {\n    if changed${guard} {\n        unsafe { ${write} };\n    }\n}`;
  for (const write of ["out.write(range)", "*out = range", "ptr::write(out, range)", "out.write_unaligned(range)"]) {
    assert.deepEqual(uncheckedOutPointers(out("", write)), ["report writes out"], write);
    assert.deepEqual(uncheckedOutPointers(out(" && !out.is_null()", write)), [], write);
  }
  const fallback = "fn report(out: *mut NSRange) {\n    if !out.is_null() {\n        unsafe { out.write(range) };\n    } else {\n        unsafe { out.write(NSRange::invalid()) };\n    }\n}";
  assert.deepEqual(uncheckedOutPointers(fallback), ["report writes out"]);
  assert.deepEqual(uncheckedOutPointers(out(" || !out.is_null()", "out.write(range)")), ["report writes out"]);
  for (const code of ["start + self.length", "range.location + range.length", "self.length + self.location"]) {
    assert.deepEqual(uncheckedRangeEnds(code), [code]);
  }
  assert.deepEqual(uncheckedRangeEnds("start.checked_add(self.length)?"), []);
});
