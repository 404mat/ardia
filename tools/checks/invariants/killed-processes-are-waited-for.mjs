import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { test } from "node:test";
import { read, root } from "../../../scripts/lib/gpui-source.mjs";

const ASSERTIONS = `
import ast, json, sys

def name(call):
    return getattr(call.func, "attr", getattr(call.func, "id", ""))

def looks_once(source):
    return [node.lineno for node in ast.walk(ast.parse(source))
            if isinstance(node, ast.Assert) or isinstance(node, ast.Call) and name(node).startswith("assert")
            if any(isinstance(part, ast.Call) and name(part) == "process_table" for part in ast.walk(node))]

json.dump([looks_once(source) for source in json.load(sys.stdin)], sys.stdout)
`;
const looksOnce = (sources) => JSON.parse(execFileSync("python3", ["-I", "-c", ASSERTIONS], { input: JSON.stringify(sources), encoding: "utf8" }));

test("no Python test looks once in the process table for a process it had killed, which can still be exiting", () => {
  assert.deepEqual(looksOnce([
    "self.assertNotIn(child, {pid for pid, _, _ in gpui.process_table()})",
    "self.assertNotIn(\n    child,\n    {pid for pid, _, _ in gpui.process_table()},\n    'left ) running',\n)",
    "assert child not in dict(process_table())",
    "assert (\n    child\n    not in dict(process_table())\n)",
    'for pid, parent, _ in gpui.process_table():\n    print(pid)\nself.assertEqual(alive.read(), b"")',
    'self.assertEqual(\n    alive.read(),\n    b"process_table()",\n)\nrows = gpui.process_table()',
  ]), [[1], [1], [1], [1], [], []]);
  const tests = execFileSync("git", ["ls-files", "*.test.py", "**/test_*.py"], { cwd: root, encoding: "utf8" }).split("\n").filter(Boolean);
  assert.ok(tests.includes("scripts/ci/test-runner.test.py"));
  const users = tests.filter((path) => read(path).includes("process_table"));
  const found = looksOnce(users.map(read)).flatMap((lines, index) => lines.map((line) => `${users[index]}:${line}`));
  assert.deepEqual(found, [], "give the process a pipe and read it to its end, as WindowsArchiveTest.lifeline does");
});
