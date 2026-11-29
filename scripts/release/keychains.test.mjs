import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, writeFileSync, readFileSync, chmodSync, mkdirSync, existsSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const lib = join(dirname(fileURLToPath(import.meta.url)), "keychains.sh");

function fakeSecurity(state) {
  const bin = join(state, "bin");
  mkdirSync(bin, { recursive: true });
  writeFileSync(join(bin, "security"), `#!/usr/bin/env python3
import json, sys
path = ${JSON.stringify(join(state, "state.json"))}
s = json.load(open(path))
args = sys.argv[1:]
if args[:2] == ["list-keychains", "-d"]:
    if "-s" in args:
        s["list"] = args[args.index("-s") + 1:]
        json.dump(s, open(path, "w"))
    else:
        for k in s["list"]:
            print(f'    "{k}"')
elif args[:2] == ["default-keychain", "-d"]:
    if "-s" in args:
        s["default"] = args[args.index("-s") + 1]
        json.dump(s, open(path, "w"))
    else:
        print(f'    "{s["default"]}"')
else:
    sys.exit(2)
`);
  chmodSync(join(bin, "security"), 0o755);
  return bin;
}

const run = (state, bin, body) =>
  spawnSync("bash", ["-c", `set -euo pipefail; . ${JSON.stringify(lib)}; ${body}`], {
    encoding: "utf8",
    env: { ...process.env, PATH: `${bin}:${process.env.PATH}` },
  });

test("the search list is saved with spaces intact, narrowed to the test keychain, then restored exactly", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const original = { default: "/Users/r/Library/Keychains/login.keychain-db", list: ["/Users/r/Library/Keychains/login.keychain-db", "/tmp/release signing/release.keychain-db"] };
  writeFileSync(join(state, "state.json"), JSON.stringify(original));
  const bin = fakeSecurity(state);
  const saved = join(state, "saved");
  let result = run(state, bin, `save_keychains ${JSON.stringify(saved)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(readFileSync(saved, "utf8").trimEnd().split("\n"), [original.default, ...original.list]);
  result = run(state, bin, `isolate_keychain "/tmp/carry dir/carry.keychain-db"`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")), { default: "/tmp/carry dir/carry.keychain-db", list: ["/tmp/carry dir/carry.keychain-db"] });
  result = run(state, bin, `restore_keychains ${JSON.stringify(saved)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")), original);
});

test("a restore that doesn't take is an error, not a quiet pass", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: "/a", list: ["/a"] }));
  const bin = fakeSecurity(state);
  writeFileSync(join(bin, "security-real"), "");
  const stuck = join(state, "stuck-bin");
  mkdirSync(stuck);
  writeFileSync(join(stuck, "security"), `#!/usr/bin/env bash\nif [ "$1" = list-keychains ] && [ "$3" != -s ]; then echo '    "/a"'; elif [ "$1" = default-keychain ] && [ "$3" != -s ]; then echo '    "/a"'; fi\n`);
  chmodSync(join(stuck, "security"), 0o755);
  const saved = join(state, "saved");
  writeFileSync(saved, "/b\n/b\n/c\n");
  const result = run(state, stuck, `restore_keychains ${JSON.stringify(saved)}`);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /wasn't restored/);
});

test("no saved file means nothing to restore", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: "/a", list: ["/a"] }));
  const bin = fakeSecurity(state);
  const result = run(state, bin, `restore_keychains ${JSON.stringify(join(state, "absent"))}`);
  assert.equal(result.status, 0, result.stderr);
});

test("a keychain is put first in a search list whose paths hold spaces, each path kept whole", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const list = ["/Users/r/Library/Keychains/login.keychain-db", "/Users/r/Library/Keychains/Team Builds.keychain-db"];
  writeFileSync(join(state, "state.json"), JSON.stringify({ default: list[0], list }));
  const bin = fakeSecurity(state);
  const added = "/tmp/release signing/release.keychain-db";
  let result = run(state, bin, `prepend_keychain ${JSON.stringify(added)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")).list, [added, ...list]);
  result = run(state, bin, `prepend_keychain ${JSON.stringify(added)}`);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(join(state, "state.json"), "utf8")).list, [added, ...list]);
});

test("a search list that can't be read stops the change before anything is set", () => {
  const state = mkdtempSync(join(tmpdir(), "keychains-"));
  const bin = join(state, "bin");
  mkdirSync(bin);
  const writes = join(state, "writes");
  writeFileSync(join(bin, "security"), `#!/usr/bin/env bash\nif [ "$3" = -s ]; then echo "$@" >> ${JSON.stringify(writes)}; exit 0; fi\necho "security: SecKeychainCopySearchList: failed" >&2\nexit 1\n`);
  chmodSync(join(bin, "security"), 0o755);
  for (const body of [`prepend_keychain "/tmp/x.keychain-db"`, `save_keychains ${JSON.stringify(join(state, "saved"))}`]) {
    const result = run(state, bin, body);
    assert.notEqual(result.status, 0, `${body}: ${result.stdout}`);
    assert.match(result.stderr, /couldn't read the (default keychain|keychain search list)/);
  }
  assert.ok(!existsSync(writes), "the search list was set from a list that couldn't be read");
  assert.ok(!existsSync(join(state, "saved")) || readFileSync(join(state, "saved"), "utf8") === "", "a snapshot was saved from a failed read");
});
