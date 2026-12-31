import { test } from "node:test";
import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { copyFileSync, mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import "../../scripts/lib/scratch-git.mjs";
import { testFolder } from "../../scripts/lib/test-folder.mjs";
import { describe, filesUnderPipefail, findEarlyReaders, findMaskedChecks, findSharedDownloads, findStdinModuleArguments, lintRepository, sourcedFiles } from "./lint-pipefail-readers.mjs";

const root = join(dirname(fileURLToPath(import.meta.url)), "..", "..");

const strict = "#!/usr/bin/env bash\nset -euo pipefail\n";
const found = (body, path = "scripts/example.sh") => findEarlyReaders(path, strict + body).map((finding) => finding.kind);

test("readers that stop early are found under pipefail", () => {
  for (const body of [
    "if printf '%s\\n' \"$x\" | grep -q y; then :; fi\n",
    "printf '%s\\n' \"$x\" | grep -qvx y || echo no\n",
    "ls | grep -E -q '^a'\n",
    "ls | grep --quiet a\n",
    "ls | grep -m1 a\n",
    "first=\"$(ls | head -1)\"\n",
    "first=\"$(ls | head -n 3)\"\n",
    "ls | sed 1q\n",
    "ls | awk '{ print; exit }'\n",
    "ls | awk -F '\\t' -v u=x '$1 == u { print; exit }'\n",
    "ls | awk 'NR > 3 { exit } { print }'\n",
    "ls | sed '/x/q'\n",
    "ls | sed -n '/x/{p;q}'\n",
    "ls | sed q\n",
    "ls | sed -e 's/a/b/' -e '1q'\n",
    "ls | sed -E '/a|b/q'\n",
    "ls | sed 's/|//;1q'\n",
    "ls | sed --expression=1q\n",
    "ls | sed -e1q\n",
    "printf '%s\\n' \"$large\" \\\\| head -1\n",
    "ls | read first\n",
    "ls |\n  grep -q a\n",
    "ls \\\n  | head -1\n",
    "ls |& head -1\n",
    'echo "$(ls | head -1)"\n',
    "x=`ls | head -1`\n",
    "(cd /tmp && ls | grep -q a)\n",
    "check='\nset -euo pipefail\nls | head -1\n'\ndocker run img bash -c \"$check\"\n",
    "check='\nset -euo pipefail\necho \"don'\"'\"'t\"\nls | head -1\n'\n",
  ]) {
    assert.equal(found(body).length, 1, body);
  }
});

test("readers that read everything, and lines that only look like pipes, are left alone", () => {
  for (const body of [
    "grep -q y <<<\"$x\"\n",
    "grep -q y file.txt\n",
    "ls | grep y >/dev/null\n",
    "ls | grep -c y\n",
    "ls | awk 'NR == 1'\n",
    "ls | awk 'NR == 1 && /a/ { found = 1 } END { exit !found }'\n",
    "[ \"$(ls | awk '{ print $1 }')\" = x ] || { echo no; exit 1; }\n",
    "true || head -1 file\n",
    "ls |& tee log\n",
    "# ls | grep -q a\n",
    "ls | sort | tail -1\n",
    "ls || grep -q a file\n",
    "echo \\| head -1\n",
    "ls | awk 'END { if (NR) { print NR } exit 0 }'\n",
    "ls | awk '{ print \"exit\" }'\n",
    "ls | sed 's/q//'\n",
    "ls | sed -n 's/.*SHA: //p'\n",
    "ls | sed '$d'\n",
    "ls | sed 's/|//'\n",
    "ls | sed --expression='s/a/b/'\n",
  ]) {
    assert.deepEqual(found(body), [], body);
  }
});

test("text that only shows a pipeline is flagged too, since the check reads text rather than parsing shell", () => {
  for (const body of [
    'echo "example | head -1"\n',
    "echo 'run ls | grep -q a first'\n",
    "cat <<'EOF'\nls | grep -q a\nEOF\n",
    "cat <<EOF\n$(printf x | head -1)\nEOF\n",
    "printf '%s\\n' $'don\\'t # literal'; ls | head -1\n",
  ]) {
    assert.equal(found(body).length, 1, body);
  }
});

test("only scripts that turn pipefail on are judged", () => {
  assert.deepEqual(findEarlyReaders("scripts/plain.sh", "#!/bin/sh\nls | grep -q a\n"), []);
  assert.deepEqual(findEarlyReaders("scripts/no-extension", "#!/usr/bin/env bash\nset -eo pipefail\nls | head -1\n").length, 1);
  assert.deepEqual(findEarlyReaders("scripts/notes.md", "set -o pipefail\nls | head -1\n"), []);
  assert.equal(findEarlyReaders(".github/workflows/x.yml", "defaults:\n  run:\n    shell: bash\nsteps:\n  - run: ls | grep -q a\n").length, 1);
  assert.deepEqual(findEarlyReaders(".github/workflows/x.yml", "steps:\n  - run: ls | grep -q a\n"), []);
  assert.equal(findEarlyReaders(".github/workflows/x.yml", "jobs:\n  a:\n    steps:\n      - run: 'ls | head -1'\n        shell: bash\n").length, 1);
  const blockStep = "defaults:\n  run:\n    shell: bash\nsteps:\n  - name: wait\n    run: |\n      grep -q ready status.txt\n      ls | head -1\n    env:\n      A: \"don't | head -1\"\n";
  assert.deepEqual(findEarlyReaders(".github/workflows/x.yml", blockStep).map((finding) => finding.line), [8]);
});

const EARLY = "first() {\n  ls | head -1\n}\n";

function repository(files) {
  const folder = testFolder("pipefail-readers-");
  for (const [path, text] of Object.entries(files)) {
    mkdirSync(dirname(join(folder, path)), { recursive: true });
    writeFileSync(join(folder, path), text);
  }
  for (const args of [["init", "-q"], ["add", "."]]) assert.equal(spawnSync("git", ["-C", folder, ...args]).status, 0);
  return folder;
}

const flagged = (files) => lintRepository(repository(files)).map(({ path, line }) => `${path}:${line}`);

test("a library is judged when a pipefail script sources it, however the path is written", () => {
  const library = "scripts/release/lib.sh";
  for (const [path, body] of [
    ["scripts/release/a.sh", 'source "$DIR/lib.sh"\n'],
    ["scripts/release/a.sh", '. "$SCRIPT_DIR/lib.sh"\n'],
    ["scripts/release/a.sh", 'source "$(dirname "$0")/lib.sh"\n'],
    ["scripts/release/a.sh", "source ./lib.sh\n"],
    ["scripts/release/a.sh", '. "$(cd "$(dirname "${BASH_SOURCE[0]//\\\\//}")/../.." && pwd -P)/scripts/release/lib.sh"\n'],
    ["scripts/build/a", '. "$here/../release/lib.sh"\n'],
    ["scripts/build/a", "source scripts/release/lib.sh\n"],
    ["scripts/build/a", '. "$ROOT/scripts/release/lib.sh" --quiet\n'],
    ["scripts/build/a", '[ -f "$x" ] && . "${root}/scripts/release/lib.sh" && first\n'],
    ["scripts/build/a", 'MODE=fast source "$root/scripts/release/lib.sh"\n'],
    ["scripts/build/a", "cd scripts/release\nsource lib.sh\n"],
    ["scripts/build/a", "bash -c '. scripts/release/lib.sh'\n"],
    ["scripts/build/a", 'bash -c "source $root/scripts/release/lib.sh"\n'],
    ["scripts/build/a", "x=`. scripts/release/lib.sh; first`\n"],
    ["scripts/build/a", 'library="$here/../release/lib.sh"\n. "$library"\n'],
    ["scripts/build/a", 'stages="$root/scripts/release"\n. "$stages/lib.sh"\n'],
    ["scripts/build/a", '. "$FROM_ANOTHER_FILE/lib.sh"\n'],
  ])
    assert.deepEqual(flagged({ [path]: strict + body, [library]: EARLY }), [`${library}:2`], body);
  const workflow = "defaults:\n  run:\n    shell: bash\nsteps:\n  - run: |\n      . scripts/release/lib.sh\n";
  assert.deepEqual(flagged({ ".github/workflows/x.yml": workflow, [library]: EARLY }), [`${library}:2`]);
});

test("a library is judged through other libraries, and libraries that source each other end the search", () => {
  const start = `${strict}. "$here/a.sh"\n`;
  assert.deepEqual(flagged({ "s/run.sh": start, "s/a.sh": '. "$here/b.sh"\n', "s/b.sh": EARLY }), ["s/b.sh:2"]);
  assert.deepEqual(flagged({ "s/run.sh": start, "s/a.sh": `. "$here/b.sh"\n${EARLY}`, "s/b.sh": `. "$here/a.sh"\n${EARLY}` }), ["s/a.sh:3", "s/b.sh:3"]);
  assert.deepEqual(flagged({ "s/run.sh": `${strict}one="$two"\ntwo="$one"\n. "$one/a.sh"\n`, "s/a.sh": EARLY }), ["s/a.sh:2"]);
});

test("a library beside the script doesn't hide one elsewhere when nothing in the script says which folder is meant", () => {
  const files = { "s/lib.sh": "harmless() { :; }\n", "other/lib.sh": EARLY };
  for (const body of [
    '. "$DIR/lib.sh"\n',
    '. "${DIR}/lib.sh"\n',
    '. "${DIR:-.}/lib.sh"\n',
    '. "$1/lib.sh"\n',
    '. "$(cd "$DIR" && pwd)/lib.sh"\n',
    'here="$DIR"\n. "$here/lib.sh"\n',
    'DIR="${DIR:-.}"\n. "$DIR/lib.sh"\n',
    '[ -n "$DIR" ] || DIR="$(dirname "$0")"\n. "$DIR/lib.sh"\n',
    'DIR=other\nNAME=lib.sh\n. "$DIR/$NAME"\n',
    '. "$DIR/$(basename "$0")/../lib.sh"\n',
    "cd other\n. ./lib.sh\n",
    "source \\\n  other/lib.sh\n",
    '. "$(cat folder)/lib.sh"\n',
  ])
    assert.deepEqual(flagged({ ...files, "s/run.sh": strict + body }), ["other/lib.sh:2"], body);
  for (const body of [
    '. "$(dirname "$0")/lib.sh"\n',
    '. \\\n  "$(dirname "$0")/lib.sh"\n',
    'NAME=lib.sh\n. "$(dirname "$0")/$NAME"\n',
    '. "${BASH_SOURCE[0]%/*}/lib.sh"\n',
    'here="$(cd "$(dirname "$0")" && pwd)"\n. "$here/lib.sh"\n',
    'root="$(cd "$(dirname "$0")/.." && pwd)"\nstages="$root/s"\n. "$stages/lib.sh"\n',
  ])
    assert.deepEqual(flagged({ ...files, "s/run.sh": strict + body }), [], body);
});

test("$0 in a library is the script that was started, not the library, and BASH_SOURCE is the library", () => {
  const files = { "s/run.sh": `${strict}. "$root/helpers/bridge.sh"\n`, "helpers/lib.sh": "harmless() { :; }\n", "s/lib.sh": EARLY };
  const started = '. "$(dirname "$0")/lib.sh"\n';
  assert.deepEqual(flagged({ ...files, "helpers/bridge.sh": started }), ["s/lib.sh:2"]);
  assert.deepEqual(flagged({ ...files, "helpers/bridge.sh": strict + started }), ["s/lib.sh:2"]);
  assert.deepEqual(flagged({ ...files, "helpers/bridge.sh": '. "$(dirname "${BASH_SOURCE[0]}")/lib.sh"\n' }), []);
});

test("a folder above the script's own is worked out, not guessed from what sits beside the script", () => {
  const run = `${strict}up="$(cd "$(dirname "$0")/.." && pwd)"\n. "$up/lib.sh"\n`;
  assert.deepEqual(flagged({ "a/b/run.sh": run, "a/b/lib.sh": "harmless() { :; }\n", "a/lib.sh": EARLY, "c/lib.sh": EARLY }), ["a/lib.sh:2"]);
});

test("variables that multiply the possible paths are read in well under a second, without losing the library", () => {
  const chain = (first, second, length = 25) => Array.from({ length }, (_, n) => `v${n}="$v${n + 1}${first}"\nv${n}="$v${n + 1}${second}"\n`).join("");
  for (const [body, library] of [
    [`${chain("", "")}v25="$root/other"\n`, "other/lib.sh"],
    [chain("/a", "/b"), `${"a/".repeat(25)}lib.sh`],
    [chain("a", "b"), `${"a".repeat(25)}/lib.sh`],
    [`${chain("", "")}v25="$v0"\n`, "other/lib.sh"],
    [chain("", "", 5000), "other/lib.sh"],
  ]) {
    const files = new Map([["s/run.sh", `${strict}${body}. "$v0/lib.sh"\n`], [library, EARLY]]);
    const start = performance.now();
    assert.deepEqual([...filesUnderPipefail(files)], ["s/run.sh", library]);
    assert.ok(performance.now() - start < 1000, body.slice(0, 40));
  }
});

test("a library no pipefail script sources is left alone", () => {
  const plain = "#!/bin/bash\n";
  assert.deepEqual(flagged({ "s/run.sh": `${plain}. "$here/a.sh"\n`, "s/a.sh": EARLY }), []);
  assert.deepEqual(flagged({ "s/run.sh": `${plain}. "$here/a.sh"\n`, "s/a.sh": '. "$here/b.sh"\n', "s/b.sh": EARLY, "s/other.sh": strict }), []);
  for (const body of ["# . s/a.sh\n", 'echo "the source run ended"\n', '. "$1"\n', '. "$dir/$name.sh"\n', "cat s/a.sh\n", ". /etc/os-release\n"])
    assert.deepEqual(flagged({ "s/run.sh": strict + body, "s/a.sh": EARLY, "s/run": plain + EARLY }), [], body);
});

test("the caller can say that a file runs under pipefail", () => {
  assert.deepEqual(findEarlyReaders("s/a.sh", EARLY), []);
  assert.deepEqual(findEarlyReaders("s/a.sh", EARLY, { underPipefail: true }).map((finding) => finding.line), [2]);
  assert.deepEqual(findEarlyReaders("s/a.sh", strict + EARLY, { underPipefail: false }), []);
  const files = new Map([["s/run.sh", `${strict}. "$here/a.sh"\n`], ["s/a.sh", EARLY], ["s/b.sh", EARLY]]);
  assert.deepEqual(sourcedFiles("s/run.sh", files.get("s/run.sh"), files), ["s/a.sh"]);
  assert.deepEqual([...filesUnderPipefail(files)], ["s/run.sh", "s/a.sh"]);
});

test("run directly, the check reads the whole repository it is in", () => {
  const check = "tools/checks/lint-pipefail-readers.mjs";
  const command = (folder) => spawnSync(process.execPath, [join(folder, check)], { encoding: "utf8", cwd: dirname(folder) });
  const folder = repository({ "scripts/run.sh": `${strict}. "$here/lib.sh"\n`, "scripts/lib.sh": EARLY, [check]: "" });
  copyFileSync(join(root, check), join(folder, check));
  const found = command(folder);
  assert.equal(found.status, 1, found.stderr);
  assert.equal(found.stdout, "scripts/lib.sh:2: head under pipefail: head -1\n");
  writeFileSync(join(folder, "scripts/lib.sh"), "first() {\n  ls | awk 'NR == 1'\n}\n");
  assert.equal(command(folder).status, 0);
  const here = command(root);
  assert.deepEqual([here.status, here.stdout, here.stderr], [0, "", ""]);
});

test("an early reader turns a match into a failure under pipefail, and reading everything does not", () => {
  const hits = (pipeline) =>
    spawnSync("bash", ["-c", `set -o pipefail\nhits=0\nfor n in $(seq 1 20); do if ${pipeline}; then hits=$((hits + 1)); fi; done\necho "$hits"\n`], {
      encoding: "utf8",
    }).stdout.trim();
  assert.equal(hits("yes first | grep -q '^first$'"), "0");
  assert.equal(hits("printf 'first\\n%.0s' $(seq 1 3000) | grep '^first$' >/dev/null"), "20");
});

const masked = (body, path = "scripts/example.sh") => findMaskedChecks(path, strict + body).map((finding) => finding.text);
const step = (run, after = "      - run: echo next\n") => `jobs:\n  a:\n    steps:\n${run}${after}`;

test("a program on the left of && is found when set -e would carry on past its failure", () => {
  const original = "case \"$check\" in\n  lint)\n    tools/checks/lint-patterns.sh --test && node tools/checks/lint-render-reach.mjs ;;\n  test) cargo test ;;\nesac\n";
  assert.deepEqual(masked(original), ["tools/checks/lint-patterns.sh --test && node tools/checks/lint-render-reach.mjs ;;"]);
  for (const body of [
    "node a.mjs && node b.mjs\necho done\n",
    "node a.mjs &&\n  node b.mjs\necho done\n",
    "node a.mjs \\\n  --flag && echo ok\necho done\n",
    "FOO=1 cargo test && echo ok\necho done\n",
    '"$root/scripts/check.sh" && echo ok\necho done\n',
    "if true; then\n  python3 a.py && echo ok\nfi\n",
  ])
    assert.equal(masked(body).length, 1, body);
  assert.equal(findMaskedChecks(".github/workflows/a.yml", step("      - run: |\n          node a.mjs && node b.mjs\n          echo done\n")).length, 1);
});

test("a && whose failure is seen, handled or only recorded is left alone", () => {
  for (const body of [
    "node a.mjs\nnode b.mjs\n",
    "node a.mjs && node b.mjs\n",
    "node a.mjs && node b.mjs || exit 1\necho done\n",
    "node a.mjs && ready=1\necho done\n",
    "if node a.mjs && node b.mjs; then echo ok; fi\necho done\n",
    "[ -f x ] && node a.mjs\necho done\n",
    "root=$(cd \"$here/..\" && pwd)\necho done\n",
    "run() {\n  node a.mjs && node b.mjs\n}\nrun\n",
    "(\n  node a.mjs && node b.mjs\n)\necho done\n",
    'node a.mjs "x && y"\necho done\n',
    "# node a.mjs && node b.mjs\necho done\n",
  ])
    assert.deepEqual(masked(body), [], body);
  assert.deepEqual(findMaskedChecks("scripts/example.sh", "#!/bin/bash\nnode a.mjs && node b.mjs\necho done\n"), []);
  assert.deepEqual(findMaskedChecks(".github/workflows/a.yml", step("      - run: node a.mjs && node b.mjs\n")), []);
  assert.deepEqual(findMaskedChecks(".github/workflows/a.yml", step("      - run: |\n          node a.mjs && node b.mjs\n")), []);
});

test("a background artifact download is found unless its folder names the artifact", () => {
  const shared = (body) => findSharedDownloads("scripts/example.sh", strict + body).length;
  assert.equal(shared('fetch() {\n  local name="$1" dest="$2"\n  gh run download "$RUN" -n "$name" -D "$dest" >"$name.log" 2>&1 &\n}\n'), 1);
  assert.equal(shared("gh run download 1 -n linux &\n"), 1);
  assert.equal(shared('gh run download 1 -n "$name" \\\n  -D dist &\n'), 1);
  assert.equal(shared('fetch() {\n  local name="$1"\n  local stage="$dl/out/$name"\n  gh run download "$RUN" -n "$name" -D "$stage" >"$name.log" 2>&1 &\n}\n'), 0);
  assert.equal(shared('gh run download 1 --name linux --dir "$tmp/linux" &\n'), 0);
  assert.equal(shared('gh run download 1 -n "$name" -D "$dest" >"$name.log" 2>&1\n'), 0);
  assert.equal(shared('gh run download 1 -n "$name" -D "$dest" && echo ok\n'), 0);
});

test("a script on node's stdin is found when it takes - for its first argument", () => {
  const misread = (body) => findStdinModuleArguments("scripts/example.sh", strict + body).length;
  assert.equal(misread("node --input-type=module - \"$dir\" <<'JS'\nconst [dir] = process.argv.slice(1);\nJS\n"), 1);
  assert.equal(misread("node - \"$dir\" <<'JS'\nconst dir = process.argv[1];\nJS\n"), 1);
  assert.equal(misread("node --input-type=module - \"$dir\" <<'JS'\nconst [dir] = process.argv.slice(2);\nJS\n"), 0);
  assert.equal(misread("node -e 'console.log(process.argv.slice(1))' \"$dir\"\n"), 0);
  const seen = spawnSync("node", ["-", "folder"], { input: "console.log(process.argv[1], process.argv[2])", encoding: "utf8" }).stdout.trim();
  assert.equal(seen, "- folder");
});

test("bash carries on past the pattern the check finds and stops at the shapes it allows", () => {
  const status = (body) => spawnSync("bash", ["-c", `${strict}${body}`], { encoding: "utf8" }).status;
  assert.equal(status("case x in\n  x) false && true ;;\nesac\ntrue\n"), 0);
  assert.equal(status("false && true\ntrue\n"), 0);
  assert.notEqual(status("false\ntrue\n"), 0);
  assert.notEqual(status("false && true\n"), 0);
  assert.notEqual(status("run() {\n  false && true\n}\nrun\ntrue\n"), 0);
  assert.notEqual(status("(\n  false && true\n)\ntrue\n"), 0);
});

test("no shell script or workflow in the repository stops reading early under pipefail or hides a failure behind &&", () => {
  const findings = lintRepository(root);
  assert.deepEqual(
    findings.map(describe),
    [],
    "Rewrite these to read all of their input (grep PAT >/dev/null, awk 'NR == 1', grep -q PAT <<<\"$output\", or capture the output first), and run a && b as two statements; `node tools/checks/lint-pipefail-readers.mjs --help` says why.",
  );
});
