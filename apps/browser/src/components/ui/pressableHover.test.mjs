import assert from "node:assert/strict";
import { readdirSync, readFileSync, statSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";
import ts from "typescript";

const SRC = fileURLToPath(new URL("../../", import.meta.url));

const sources = (dir) =>
  readdirSync(dir).flatMap((name) => {
    const path = join(dir, name);
    return statSync(path).isDirectory() ? sources(path) : /\.tsx$/.test(name) ? [path] : [];
  });

test("a Pressable hovers through onHoverIn and onHoverOut, since the patched Pressable drops onMouseEnter and onMouseLeave without them", () => {
  const found = [];
  for (const path of sources(SRC)) {
    const file = ts.createSourceFile(path, readFileSync(path, "utf8"), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    const visit = (node) => {
      if ((ts.isJsxOpeningElement(node) || ts.isJsxSelfClosingElement(node)) && node.tagName.getText(file) === "Pressable") {
        const names = node.attributes.properties.filter(ts.isJsxAttribute).map((a) => a.name.getText(file));
        const mouse = names.includes("onMouseEnter") || names.includes("onMouseLeave");
        if (mouse && !names.includes("onHoverIn") && !names.includes("onHoverOut")) found.push(`${relative(SRC, path)}:${file.getLineAndCharacterOfPosition(node.getStart(file)).line + 1}`);
      }
      ts.forEachChild(node, visit);
    };
    visit(file);
  }
  assert.deepEqual(found, []);
});
