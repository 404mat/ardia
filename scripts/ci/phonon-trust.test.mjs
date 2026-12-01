import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";

const REPO = fileURLToPath(new URL("../../", import.meta.url));
const ACTION = readFileSync(join(REPO, ".github/actions/phonon-android/action.yml"), "utf8").replace(/\r\n/g, "\n");
const WORKFLOWS = join(REPO, ".github/workflows");

test("only main's own runs save the Phonon cache main and release builds restore", () => {
  assert.match(ACTION, /\n        TRUSTED: \$\{\{ github\.ref == 'refs\/heads\/main' && github\.event_name != 'pull_request' \}\}\n/);
  assert.match(ACTION, /if \[ "\$TRUSTED" = true \]; then echo "save=\$trusted" >> "\$GITHUB_OUTPUT"; else echo "save=phonon-android-v1-scoped-\$scope-/);
  const saves = ACTION.split("\n    - ").filter((step) => /uses: actions\/cache\/save@/.test(step));
  assert.equal(saves.length, 1, "one save step");
  assert.match(saves[0], /\n        key: \$\{\{ steps\.key\.outputs\.save \}\}\n?$/);
  const restores = ACTION.split("\n    - ").filter((step) => /uses: actions\/cache\/restore@/.test(step));
  assert.equal(restores.length, 1, "one restore step");
  assert.match(restores[0], /\n        key: \$\{\{ steps\.key\.outputs\.save \}\}\n        restore-keys: \$\{\{ steps\.key\.outputs\.trusted \}\}\n?$/);
});

test("no workflow that builds Phonon runs on pull_request_target", () => {
  const users = readdirSync(WORKFLOWS).filter((name) => readFileSync(join(WORKFLOWS, name), "utf8").includes("uses: ./.github/actions/phonon-android"));
  assert.ok(users.length >= 3, `the Android workflows build Phonon (found ${users.join(", ")})`);
  for (const name of users) assert.doesNotMatch(readFileSync(join(WORKFLOWS, name), "utf8"), /\n  pull_request_target:/, name);
});
