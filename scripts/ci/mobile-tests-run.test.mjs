import assert from "node:assert/strict";
import { test } from "node:test";
import { boundaryTestsNothingRuns, manifestProblems, MANIFEST, mobileTestsNothingRuns, repository, SHARED_TESTS } from "./mobile-tests-run.mjs";

const WORKFLOW = ".github/workflows/_mobile.yml";
const CHECKS_ACTION = ".github/actions/checks/action.yml";
const LOGIN_TEST = `${SHARED_TESTS}com/ardia/logins/LoginStoreTest.kt`;
const POLICY_TEST = `${SHARED_TESTS}com/ardia/research/ResearchAddressPolicyTest.kt`;
const DEBUG_ONLY_TEST = "apps/android/app/src/testDebug/kotlin/com/ardia/android/MainThreadPolicyKeepsAndroidsOwnTest.kt";
const NOT_RUN = {
  "mobile/shared/android/src/androidTest/": { files: 26, why: "needs a device, #13260" },
};
const MOST_UNCOMPILED = 70;

const repo = repository();
const uncompiled = JSON.parse(repo.read(MANIFEST)).uncompiled;
const known = new Set(uncompiled.map((path) => SHARED_TESTS + path));
const unrun = mobileTestsNothingRuns(repo);
const edited = (path, edit) => {
  const text = edit(repo.read(path));
  assert.notEqual(text, repo.read(path), `the edit changes ${path}`);
  return { ...repo, read: (file) => (file === path ? text : repo.read(file)) };
};
const newlyUnrun = (changed) => mobileTestsNothingRuns(changed).filter((path) => !unrun.includes(path));
const reported = (check, targetRepo = repo) => boundaryTestsNothingRuns([{ id: "demo:row", checks: [check] }], targetRepo).map((entry) => entry.check);

test("CI runs every Kotlin and Swift test file of the phone apps", () => {
  const folderOf = (path) => Object.keys(NOT_RUN).find((folder) => path.startsWith(folder));
  assert.deepEqual(unrun.filter((path) => !known.has(path) && !folderOf(path)), [], `nothing runs these: a test of Kotlin shared from mobile/shared belongs under app or engine in ${MANIFEST}, and any other in a module or package ${WORKFLOW} tests`);
  for (const [folder, { files, why }] of Object.entries(NOT_RUN)) {
    const found = unrun.filter((path) => path.startsWith(folder)).length;
    assert.ok(found <= files, `${folder} (${why}) grew from ${files} to ${found} files nothing runs`);
  }
});

test("the shared test manifest is exact and its uncompiled list only shrinks", () => {
  assert.deepEqual(manifestProblems(repo), []);
  assert.ok(uncompiled.length <= MOST_UNCOMPILED, `uncompiled grew to ${uncompiled.length}: compile the test with the module that compiles its subject (#13261)`);
});

test("unhooking a module's test task, its shared sources or an entry is reported", () => {
  const withoutEngine = newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :engine:testDebugUnitTest", "")));
  assert.ok(withoutEngine.includes(LOGIN_TEST) && withoutEngine.length > 80);
  const withoutApp = newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :app:testDebugUnitTest", "")));
  assert.ok(withoutApp.includes(POLICY_TEST) && withoutApp.some((path) => path.startsWith("apps/android/app/src/test/")));
  assert.equal(newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :design:testDebugUnitTest", ""))).length, 3);
  assert.ok(newlyUnrun(edited("apps/android/engine/build.gradle.kts", (text) => text.replace("addGeneratedSourceDirectory(sharePhoneTests,", "addGeneratedSourceDirectory(sharePageEngine,"))).includes(LOGIN_TEST));
  assert.deepEqual(newlyUnrun(edited(MANIFEST, (text) => text.replace('"com/ardia/logins/*.kt",', ""))).filter((path) => path === LOGIN_TEST), [LOGIN_TEST]);
  assert.ok(newlyUnrun(edited(WORKFLOW, (text) => text.replace("--package-path apps/ios/ArdiaUI", "--package-path elsewhere"))).length > 100);
});

test("a debug-only test runs with its module's debug tests, and only with them", () => {
  assert.ok(repo.files.includes(DEBUG_ONLY_TEST) && !unrun.includes(DEBUG_ONLY_TEST));
  const withoutApp = newlyUnrun(edited(WORKFLOW, (text) => text.replace(" :app:testDebugUnitTest", "")));
  assert.ok(withoutApp.includes(DEBUG_ONLY_TEST));
});

test("a new test file in no list is reported", () => {
  const added = [`${SHARED_TESTS}com/ardia/phone/BrandNewTest.kt`, "apps/android/store/src/test/kotlin/StoreTest.kt", "apps/android/app/src/testRelease/kotlin/ReleaseOnlyTest.kt", "mobile/shared/android/src/androidTest/java/com/ardia/NewTest.kt", "apps/ios/Extra/Tests/ExtraTests/ExtraTests.swift"];
  assert.deepEqual(newlyUnrun({ ...repo, files: [...repo.files, ...added] }), [...added].sort());
});

test("a boundary row citing a test CI doesn't run is reported on every platform", () => {
  const crate = "crates/demo/src/lib.rs";
  const vendored = "third_party/gpui/gpui_demo/src/lib.rs";
  const patched = "third_party/gpui/gpui_wgpu/src/demo.rs";
  assert.ok(repo.read("Cargo.toml").includes('"third_party/gpui/gpui_wgpu"'), "named in the manifest, but not a member");
  const texts = { [patched]: "#[test]\nfn unlisted() {}\n", [crate]: "#[test]\nfn unlisted() {}\n", [vendored]: "#[test]\nfn unlisted() {}\n", "third_party/gpui/gpui_windows/src/demo.rs": "#[test]\nfn kept() {}\n", "crates/shell/src/demo.rs": "#[test]\n#[ignore]\nfn skipped() {}\n\n#[test]\nfn kept() {}\n\nfn guard() {}\n" };
  const unhooked = "mobile/shared/ios/Demo/Tests/DemoTests/DemoTests.swift";
  const demo = { ...repo, files: [...repo.files, unhooked], read: (path) => texts[path] ?? repo.read(path) };
  const cited = (check) => boundaryTestsNothingRuns([{ id: "demo:row", checks: [check] }], demo).length === 1;
  for (const check of [
    `${SHARED_TESTS}${uncompiled[0]}`,
    "mobile/shared/android/src/androidTest/java/com/ardia/logins/PageLoginsWorldTest.kt#a",
    `${unhooked}#a`,
    `${crate}#unlisted`,
    `${vendored}#unlisted`,
    `${patched}#unlisted`,
    "crates/shell/src/demo.rs#skipped",
    "engine/windows/tests/webui_policy_test.cc#a",
    "engine/linux/tests/nobody_names_this_test.cc",
    "apps/browser/src/nobody.test.mjs",
  ]) assert.ok(cited(check), `${check} should be reported`);
  for (const check of [
    `${LOGIN_TEST}#hostileRecordsNeverReachTheIndex`,
    "apps/ios/ArdiaUI/Tests/ArdiaWebTests/MediaReporterTests.swift#a",
    "crates/shell/src/demo.rs#kept",
    "third_party/gpui/gpui_windows/src/demo.rs#kept",
    "crates/shell/src/demo.rs#guard",
    "engine/windows/tests/profile_op_policy_test.cc",
    "engine/linux/tests/test_hand_off.py#a",
    "engine/linux/tests/page_messages_test.cc",
    "tools/checks/invariants.test.mjs",
  ]) assert.ok(!cited(check), `${check} runs in CI`);
});

test("CI globbed and subshell-wrapped node --test invocations are tracked", () => {
  assert.deepEqual(reported("apps/dashboard/src/server/replays.test.ts"), []);
  assert.deepEqual(reported("apps/dashboard/src/top.test.ts"), []);
  const withoutDashboard = edited(CHECKS_ACTION, (text) =>
    text.replace('        (cd apps/dashboard && node --import ./test-resolve.mjs --test "src/**/*.test.ts")\n', ""),
  );
  assert.deepEqual(reported("apps/dashboard/src/server/replays.test.ts", withoutDashboard), ["apps/dashboard/src/server/replays.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/src/top.test.ts", withoutDashboard), ["apps/dashboard/src/top.test.ts"]);
  const narrowedDashboard = edited(CHECKS_ACTION, (text) =>
    text.replace('"src/**/*.test.ts"', '"src/lib/*.test.ts"'),
  );
  assert.deepEqual(reported("apps/dashboard/src/server/replays.test.ts", narrowedDashboard), ["apps/dashboard/src/server/replays.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/src/lib/attention-model.test.ts", narrowedDashboard), []);
  assert.deepEqual(reported("plugins/cloud-vault/test/vault.test.ts"), []);
  const withoutCloudVault = edited(CHECKS_ACTION, (text) =>
    text.replace("plugins/cloud-vault/test/*.test.ts ", ""),
  );
  assert.deepEqual(reported("plugins/cloud-vault/test/vault.test.ts", withoutCloudVault), ["plugins/cloud-vault/test/vault.test.ts"]);
  assert.deepEqual(reported("apps/site/server/test/server.test.mjs"), []);
  const withoutRootSite = edited("package.json", (text) =>
    text.replace(' \\"apps/site/server/test/*.test.mjs\\"', ""),
  );
  assert.deepEqual(reported("apps/site/server/test/server.test.mjs", withoutRootSite), []);
  const withoutSiteAction = {
    ...withoutRootSite,
    read: (file) => (file === CHECKS_ACTION
      ? withoutRootSite.read(file).replace('        node --test "apps/site/server/test/*.test.mjs"\n', "")
      : withoutRootSite.read(file)),
  };
  assert.notEqual(withoutSiteAction.read(CHECKS_ACTION), repo.read(CHECKS_ACTION));
  assert.deepEqual(reported("apps/site/server/test/server.test.mjs", withoutSiteAction), ["apps/site/server/test/server.test.mjs"]);
  assert.deepEqual(reported("apps/ios/scripts/sample.test.mjs"), []);
  assert.deepEqual(reported("engine/scripts/pgo/sample.test.mjs"), []);
});

test("subshell cwd does not leak and flags or redirections are ignored", () => {
  assert.deepEqual(reported("apps/dashboard/other/foo.test.ts"), ["apps/dashboard/other/foo.test.ts"]);
  assert.deepEqual(reported("apps/browser/src/nobody.test.mjs"), ["apps/browser/src/nobody.test.mjs"]);
  const leakedCheck = edited(CHECKS_ACTION, (text) =>
    text.replace(
      '        (cd apps/dashboard && node --import ./test-resolve.mjs --test "src/**/*.test.ts")\n',
      '        (cd apps/dashboard && node --import ./test-resolve.mjs --test "src/**/*.test.ts") && node --test "after-subshell/*.test.ts"\n        node --test "other/*.test.ts"\n',
    ),
  );
  assert.deepEqual(reported("apps/dashboard/other/foo.test.ts", leakedCheck), ["apps/dashboard/other/foo.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/after-subshell/foo.test.ts", leakedCheck), ["apps/dashboard/after-subshell/foo.test.ts"]);
  assert.deepEqual(reported("other/foo.test.ts", leakedCheck), []);
  assert.deepEqual(reported("after-subshell/foo.test.ts", leakedCheck), []);
  const flaggedCheck = edited(CHECKS_ACTION, (text) =>
    text.replace(
      '        (cd apps/dashboard && node --import ./test-resolve.mjs --test "src/**/*.test.ts")\n',
      '        (cd apps/dashboard && node --test --import "./helper/*.test.ts" --test-name-pattern "named/*.test.ts" "src/**/*.test.ts" > "redir/*.test.ts" 2>&1 &)\n',
    ),
  );
  assert.deepEqual(reported("apps/dashboard/helper/a.test.ts", flaggedCheck), ["apps/dashboard/helper/a.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/named/a.test.ts", flaggedCheck), ["apps/dashboard/named/a.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/redir/a.test.ts", flaggedCheck), ["apps/dashboard/redir/a.test.ts"]);
  assert.deepEqual(reported("apps/dashboard/src/server/replays.test.ts", flaggedCheck), []);
});
