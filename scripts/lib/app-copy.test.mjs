import assert from "node:assert/strict";
import { execFileSync, spawnSync } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, realpathSync, statSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { AD_HOC, BENCH_BUNDLE_ID, BENCH_BUNDLE_NAME, benchCopyProblem, benchEntitlements, identityFromCodesign, INJECTION_ENTITLEMENTS, isRestrictedEntitlement, keepCopy, prepareApp, removeCopies, signAsBenchCopy, unregisterProblem, untouchedCopy } from "./app-copy.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const macTest = (name, fn) => test(name, { skip: process.platform !== "darwin" && "codesign is macOS only" }, fn);

const FAKE_ID = "dev.ardia.fake";
const PLIST = `<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict><key>CFBundleExecutable</key><string>Fake</string><key>CFBundleIdentifier</key><string>${FAKE_ID}</string><key>CFBundleName</key><string>Fake</string></dict></plist>`;
const entitlements = (entries) => `<?xml version="1.0" encoding="UTF-8"?><!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd"><plist version="1.0"><dict>${entries.map((e) => (typeof e === "string" ? `<key>${e}</key><true/>` : `<key>${e[0]}</key>${e[1]}`)).join("")}</dict></plist>`;
const RESTRICTED = [["keychain-access-groups", "<array><string>TEAM.com.ardia.browser</string></array>"], ["com.apple.developer.team-identifier", "<string>TEAM</string>"], ["com.apple.application-identifier", "<string>TEAM.com.ardia.browser</string>"]];

function fakeApp({ debug = false, bundle = true, granted = [], profile = false } = {}) {
  const dir = mkdtempSync(join(tmpdir(), "app-copy-"));
  const app = join(dir, "Fake.app");
  mkdirSync(join(app, "Contents/MacOS"), { recursive: true });
  mkdirSync(join(app, "Contents/Resources"), { recursive: true });
  writeFileSync(join(app, "Contents/Info.plist"), PLIST);
  copyFileSync("/usr/bin/true", join(app, "Contents/MacOS/Fake"));
  if (bundle) writeFileSync(join(app, "Contents/Resources/main.jsbundle"), "shipped");
  if (profile) writeFileSync(join(app, "Contents/embedded.provisionprofile"), "profile");
  writeFileSync(join(app, "Contents/Resources/strings.txt"), "sealed");
  const plist = join(dir, "ent.plist");
  writeFileSync(plist, entitlements([...(debug ? ["com.apple.security.get-task-allow"] : []), ...granted]));
  execFileSync("codesign", ["--force", "--sign", "-", "--entitlements", plist, app], { stdio: "ignore" });
  const own = join(dir, "own.jsbundle");
  writeFileSync(own, "shipped");
  const other = join(dir, "other.jsbundle");
  writeFileSync(other, "the tree");
  return { dir, app, own, other };
}

const inodeOf = (path) => statSync(path).ino;
const plistValue = (app, key) => execFileSync("plutil", ["-extract", key, "raw", join(app, "Contents/Info.plist")], { encoding: "utf8" }).trim();
const signature = (app) => spawnSync("codesign", ["-dvv", app], { encoding: "utf8" }).stderr;
const grantedOf = (app) => execFileSync("codesign", ["-d", "--entitlements", "-", "--xml", app], { encoding: "utf8", stdio: ["ignore", "pipe", "ignore"] });
const satisfies = (app, requirement) => spawnSync("codesign", ["--verify", `-R=${requirement}`, app], { stdio: "ignore" }).status === 0;

macTest("a release app run with its own bundle and no injection is cloned untouched: no ip.txt, no re-sign", () => {
  const { dir, app, own } = fakeApp();
  const copy = prepareApp(app, join(dir, "out"), { bundle: own });
  assert.equal(existsSync(join(copy, "Contents/Resources/ip.txt")), false);
  execFileSync("codesign", ["--verify", "--strict", copy]);
  assert.equal(readFileSync(join(copy, "Contents/Resources/main.jsbundle"), "utf8"), "shipped");
  assert.equal(plistValue(copy, "CFBundleIdentifier"), FAKE_ID);
});

macTest("every call clones the source again instead of reusing a copy left on disk", () => {
  const { dir, app, own } = fakeApp();
  const first = prepareApp(app, join(dir, "out"), { bundle: own });
  const made = inodeOf(join(first, "Contents/Info.plist"));
  writeFileSync(join(first, "Contents/Resources/main.jsbundle"), "tampered");
  const second = prepareApp(app, join(dir, "out"), { bundle: own });
  assert.equal(second, first);
  assert.notEqual(inodeOf(join(second, "Contents/Info.plist")), made);
  assert.equal(readFileSync(join(second, "Contents/Resources/main.jsbundle"), "utf8"), "shipped");
  execFileSync("codesign", ["--verify", "--strict", second]);
});

macTest("a copy left from another bundle is cloned fresh", () => {
  const { dir, app, own, other } = fakeApp();
  prepareApp(app, join(dir, "out"), { bundle: other });
  const copy = prepareApp(app, join(dir, "out"), { bundle: own });
  assert.equal(existsSync(join(copy, "Contents/Resources/ip.txt")), false);
  assert.equal(readFileSync(join(copy, "Contents/Resources/main.jsbundle"), "utf8"), "shipped");
  execFileSync("codesign", ["--verify", "--strict", copy]);
});

macTest("another bundle is swapped in and the copy signed ad hoc as the bench copy", () => {
  const { dir, app, other } = fakeApp();
  const copy = prepareApp(app, join(dir, "out"), { bundle: other });
  assert.equal(readFileSync(join(copy, "Contents/Resources/main.jsbundle"), "utf8"), "the tree");
  assert.equal(existsSync(join(copy, "Contents/Resources/ip.txt")), true);
  execFileSync("codesign", ["--verify", "--strict", copy]);
  assert.match(signature(copy), /^Signature=adhoc$/m);
  assert.equal(plistValue(copy, "CFBundleIdentifier"), BENCH_BUNDLE_ID);
});

macTest("a debug build still gets ip.txt, so it can't load Metro's code instead of its bundle", () => {
  const { dir, app, own } = fakeApp({ debug: true });
  const copy = prepareApp(app, join(dir, "out"), { bundle: own });
  assert.equal(existsSync(join(copy, "Contents/Resources/ip.txt")), true);
  execFileSync("codesign", ["--verify", "--strict", copy]);
});

macTest("the injection entitlements make an ad hoc copy with its own bundle id that can't pass for the source", () => {
  const { dir, app, own } = fakeApp({ granted: ["com.apple.security.device.camera"] });
  assert.ok(satisfies(app, `identifier "${FAKE_ID}"`));
  const copy = prepareApp(app, join(dir, "out"), { bundle: own, entitlements: INJECTION_ENTITLEMENTS });
  const granted = grantedOf(copy);
  for (const key of INJECTION_ENTITLEMENTS) assert.match(granted, new RegExp(key.replaceAll(".", "\\.")));
  assert.match(granted, /com\.apple\.security\.device\.camera/);
  const signed = signature(copy);
  assert.match(signed, /^Signature=adhoc$/m);
  assert.doesNotMatch(signed, /^Authority=/m);
  assert.match(signed, new RegExp(`^Identifier=${BENCH_BUNDLE_ID.replaceAll(".", "\\.")}$`, "m"));
  assert.match(signed, /flags=0x10002\(adhoc,runtime\)/);
  assert.equal(plistValue(copy, "CFBundleIdentifier"), BENCH_BUNDLE_ID);
  assert.equal(plistValue(copy, "CFBundleName"), BENCH_BUNDLE_NAME);
  assert.equal(satisfies(copy, `identifier "${FAKE_ID}"`), false);
  assert.ok(satisfies(copy, `identifier "${BENCH_BUNDLE_ID}"`));
  execFileSync("codesign", ["--verify", "--strict", "--deep", copy]);
});

macTest("a bench copy drops the provisioning profile and the entitlements only a team signature may carry", () => {
  const { dir, app, own } = fakeApp({ granted: [...RESTRICTED, "com.apple.security.device.audio-input"], profile: true });
  const copy = prepareApp(app, join(dir, "out"), { bundle: own, entitlements: INJECTION_ENTITLEMENTS });
  const granted = grantedOf(copy);
  for (const [key] of RESTRICTED) assert.doesNotMatch(granted, new RegExp(`<key>${key.replaceAll(".", "\\.")}</key>`));
  assert.match(granted, /com\.apple\.security\.device\.audio-input/);
  assert.equal(existsSync(join(copy, "Contents/embedded.provisionprofile")), false);
});

test("bench entitlements keep the app's own grants, add the missing ones and drop restricted keys", () => {
  assert.deepEqual(
    benchEntitlements({ "com.apple.security.device.camera": true, "keychain-access-groups": ["T.x"], "com.apple.developer.icloud-services": ["CloudKit"], "com.apple.application-identifier": "T.x", "com.apple.team-identifier": "T" }, ["com.apple.security.cs.allow-dyld-environment-variables"]),
    { "com.apple.security.device.camera": true, "com.apple.security.cs.allow-dyld-environment-variables": true },
  );
  assert.equal(isRestrictedEntitlement("com.apple.security.cs.disable-library-validation"), false);
  assert.equal(isRestrictedEntitlement("keychain-access-groups"), true);
});

test("prepareApp never signs with the source's identity, only ad hoc", () => {
  const source = readFileSync(join(here, "app-copy.mjs"), "utf8");
  const signs = source.split("\n").filter((l) => /"--sign"/.test(l));
  assert.equal(AD_HOC, "-");
  assert.ok(signs.length >= 1);
  for (const line of signs) assert.match(line, /"--sign", AD_HOC,/, line);
  assert.doesNotMatch(source.slice(source.indexOf("export function prepareApp")), /signingIdentity\(/);
});

test("untouchedCopy: only an unchanged release bundle without missing entitlements skips the re-sign", () => {
  const dir = mkdtempSync(join(tmpdir(), "app-copy-plain-"));
  const app = join(dir, "Plain.app");
  mkdirSync(join(app, "Contents/Resources"), { recursive: true });
  writeFileSync(join(app, "Contents/Resources/main.jsbundle"), "shipped");
  const own = join(dir, "own.jsbundle");
  writeFileSync(own, "shipped");
  const other = join(dir, "other.jsbundle");
  writeFileSync(other, "the tree");
  const granted = "<plist><dict></dict></plist>";
  assert.equal(untouchedCopy({ source: app, bundle: null, granted, missing: [] }), true);
  assert.equal(untouchedCopy({ source: app, bundle: own, granted, missing: [] }), true);
  assert.equal(untouchedCopy({ source: app, bundle: other, granted, missing: [] }), false);
  assert.equal(untouchedCopy({ source: app, bundle: own, granted, missing: ["x"] }), false);
  assert.equal(untouchedCopy({ source: app, bundle: own, granted: "<key>com.apple.security.get-task-allow</key>", missing: [] }), false);
  assert.equal(untouchedCopy({ source: app, bundle: own, granted, requested: INJECTION_ENTITLEMENTS, missing: [] }), false);
  assert.equal(untouchedCopy({ source: app, bundle: null, granted, requested: ["x"], missing: [] }), false);
  for (const key of INJECTION_ENTITLEMENTS) {
    assert.equal(untouchedCopy({ source: app, bundle: own, granted: `<key>${key}</key><true/>`, grantedJson: { [key]: true }, missing: [] }), false);
    assert.equal(untouchedCopy({ source: app, bundle: null, granted, grantedJson: { [key]: true }, missing: [] }), false);
  }
});

macTest("a source that already grants the injection entitlements is never handed out with its own signature and bundle id", () => {
  for (const granted of [INJECTION_ENTITLEMENTS, [INJECTION_ENTITLEMENTS[1]]]) {
    const { dir, app, own } = fakeApp({ granted });
    for (const options of [{ bundle: own }, { bundle: null }, { bundle: own, entitlements: INJECTION_ENTITLEMENTS }]) {
      const copy = prepareApp(app, join(dir, "out"), options);
      const signed = signature(copy);
      assert.match(signed, /^Signature=adhoc$/m);
      assert.match(signed, new RegExp(`^Identifier=${BENCH_BUNDLE_ID.replaceAll(".", "\\.")}$`, "m"));
      assert.equal(plistValue(copy, "CFBundleIdentifier"), BENCH_BUNDLE_ID);
      assert.equal(satisfies(copy, `identifier "${FAKE_ID}"`), false);
    }
  }
});

macTest("signAsBenchCopy drops restricted entitlements itself and names the copy Ardia Bench everywhere", () => {
  const { dir, app } = fakeApp();
  const copy = join(dir, "Copy.app");
  execFileSync("cp", ["-cR", app, copy]);
  signAsBenchCopy(copy, dir, { "keychain-access-groups": ["TEAM.x"], "com.apple.developer.team-identifier": "TEAM", "com.apple.security.device.camera": true });
  const granted = grantedOf(copy);
  assert.doesNotMatch(granted, /keychain-access-groups|com\.apple\.developer\./);
  assert.match(granted, /com\.apple\.security\.device\.camera/);
  assert.equal(plistValue(copy, "CFBundleName"), BENCH_BUNDLE_NAME);
  assert.equal(plistValue(copy, "CFBundleDisplayName"), BENCH_BUNDLE_NAME);
});

macTest("a source app whose bundle was edited without re-signing fails before launch, asking for a re-sign, instead of handing out a broken copy", () => {
  const { dir, app, own } = fakeApp();
  prepareApp(app, join(dir, "out"), { bundle: own });
  writeFileSync(join(app, "Contents/Resources/main.jsbundle"), "edited in place");
  writeFileSync(own, "edited in place");
  assert.throws(() => prepareApp(app, join(dir, "out"), { bundle: own }), /re-sign the source app/);
  assert.throws(() => prepareApp(app, join(dir, "fresh"), { bundle: own }), /re-sign the source app/);
});

macTest("a copy isn't handed out when any sealed resource of the source changed without a re-sign, not only its bundle", () => {
  const { dir, app, own } = fakeApp();
  prepareApp(app, join(dir, "out"), { bundle: own });
  writeFileSync(join(app, "Contents/Resources/strings.txt"), "edited in place");
  assert.throws(() => prepareApp(app, join(dir, "out"), { bundle: own }), /re-sign the source app/);
});

macTest("removeCopies deletes every copy made so far", () => {
  const { dir, app, own, other } = fakeApp();
  const plain = prepareApp(app, join(dir, "plain"), { bundle: own });
  const injected = prepareApp(app, join(dir, "injected"), { bundle: other, entitlements: INJECTION_ENTITLEMENTS });
  assert.ok(existsSync(plain) && existsSync(injected) && existsSync(join(dir, "injected/entitlements.plist")));
  removeCopies();
  assert.equal(existsSync(plain), false);
  assert.equal(existsSync(injected), false);
  assert.equal(existsSync(join(dir, "injected/entitlements.plist")), false);
});

macTest("removeCopies keeps going past a copy it can't remove", () => {
  const { dir, app } = fakeApp();
  const first = prepareApp(app, join(dir, "first"), { entitlements: INJECTION_ENTITLEMENTS });
  const second = prepareApp(app, join(dir, "second"), { entitlements: INJECTION_ENTITLEMENTS });
  const removed = [];
  const failed = removeCopies({
    unregister: (copy) => {
      if (copy === first) throw new Error("lsregister gone");
    },
    remove: (file) => {
      if (file === first) throw new Error("busy");
      removed.push(file);
      execFileSync("rm", ["-rf", file]);
    },
  });
  assert.equal(failed.length, 2);
  assert.ok(removed.includes(second));
  assert.ok(removed.includes(join(dir, "first/entitlements.plist")));
  assert.equal(existsSync(second), false);
  assert.equal(existsSync(first), true);
});

macTest("removeCopies records an lsregister that fails to start or exits non-zero, and still deletes the copy", () => {
  const { dir, app } = fakeApp();
  const missing = prepareApp(app, join(dir, "missing"), { entitlements: INJECTION_ENTITLEMENTS });
  const refused = prepareApp(app, join(dir, "refused"), { entitlements: INJECTION_ENTITLEMENTS });
  const killed = prepareApp(app, join(dir, "killed"), { entitlements: INJECTION_ENTITLEMENTS });
  const fine = prepareApp(app, join(dir, "fine"), { entitlements: INJECTION_ENTITLEMENTS });
  const results = new Map([
    [missing, { error: Object.assign(new Error("spawnSync lsregister ENOENT"), { code: "ENOENT" }), status: null }],
    [refused, { status: 3, signal: null, stderr: "lsregister: database locked\n" }],
    [killed, { status: null, signal: "SIGTERM" }],
    [fine, { status: 1, signal: null, stderr: `failed to scan ${"/x/Fine.app"}: -10814\n from spotlight` }],
  ]);
  const failed = removeCopies({ unregister: (copy) => results.get(copy) });
  assert.deepEqual(failed, [`${missing}: lsregister -u failed: ENOENT`, `${refused}: lsregister -u exited 3 (lsregister: database locked)`, `${killed}: lsregister -u exited SIGTERM`]);
  for (const copy of [missing, refused, killed, fine]) assert.equal(existsSync(copy), false);
});

test("an lsregister result is a problem only when it couldn't run or didn't exit 0", () => {
  assert.equal(unregisterProblem({ status: 0 }), null);
  assert.equal(unregisterProblem(undefined), null);
  assert.equal(unregisterProblem({ error: new Error("timed out"), status: null }), "lsregister -u failed: timed out");
  assert.equal(unregisterProblem({ error: Object.assign(new Error("x"), { code: "ETIMEDOUT" }) }), "lsregister -u failed: ETIMEDOUT");
  assert.equal(unregisterProblem({ status: 1 }), "lsregister -u exited 1");
  assert.equal(unregisterProblem({ status: 1, stderr: "failed to scan /x/A.app: -10814\n from spotlight" }), null);
  assert.equal(unregisterProblem({ status: 2, stderr: "failed to scan /x/A.app: -10814" }), "lsregister -u exited 2 (failed to scan /x/A.app: -10814)");
  assert.equal(unregisterProblem({ status: 1, stderr: "failed to scan /x/A.app: -108140" }), "lsregister -u exited 1 (failed to scan /x/A.app: -108140)");
});

macTest("the real lsregister counts a copy that was never registered as cleaned up", () => {
  const { dir, app } = fakeApp();
  prepareApp(app, join(dir, "never"), { entitlements: INJECTION_ENTITLEMENTS });
  assert.deepEqual(removeCopies(), []);
});

macTest("keepCopy takes a copy off the list removeCopies deletes", () => {
  const { dir, app } = fakeApp();
  const copy = prepareApp(app, join(dir, "out"), { entitlements: INJECTION_ENTITLEMENTS });
  assert.equal(keepCopy(copy), true);
  removeCopies();
  assert.equal(existsSync(copy), true);
});

macTest("--prepared accepts only a sealed ad hoc bench copy with both injection entitlements set to true", () => {
  const { dir, app } = fakeApp();
  const copy = prepareApp(app, join(dir, "bench"), { entitlements: INJECTION_ENTITLEMENTS, keep: true });
  assert.equal(benchCopyProblem(copy), null);
  const plain = prepareApp(app, join(dir, "plain"), { keep: true });
  assert.match(benchCopyProblem(plain), /isn't signed as com\.ardia\.browser\.benchtest/);
  const falsy = join(dir, "falsy.plist");
  writeFileSync(falsy, entitlements(INJECTION_ENTITLEMENTS.map((key) => [key, "<false/>"])));
  const lying = join(dir, "lying/Ardia.app");
  mkdirSync(dirname(lying), { recursive: true });
  execFileSync("cp", ["-cR", copy, lying]);
  execFileSync("codesign", ["--force", "--sign", "-", "--identifier", BENCH_BUNDLE_ID, "--entitlements", falsy, lying], { stdio: "ignore" });
  assert.match(benchCopyProblem(lying), /not granted/);
  writeFileSync(join(copy, "Contents/Resources/strings.txt"), "edited after signing");
  assert.match(benchCopyProblem(copy), /doesn't verify/);
  const link = join(dir, "Linked.app");
  symlinkSync("/System/Applications/Calculator.app", link);
  assert.equal(benchCopyProblem(link) === null, false);
  const installed = readdirSync("/Applications").map((name) => join("/Applications", name)).find((path) => path.endsWith(".app") && realpathSync(path).startsWith("/Applications/"));
  if (installed) {
    const intoApplications = join(dir, "Installed.app");
    symlinkSync(installed, intoApplications);
    assert.match(benchCopyProblem(intoApplications), /installed in \/Applications/);
  }
});

test("--prepared refuses a copy when codesign itself fails, whatever it printed", () => {
  const signed = { status: 0, stderr: `Signature=adhoc\nIdentifier=${BENCH_BUNDLE_ID}\n`, stdout: "" };
  assert.match(benchCopyProblem("/tmp/none.app", { run: () => ({ ...signed, status: 1, stderr: "invalid signature" }) }), /doesn't verify \(invalid signature\)/);
  assert.match(benchCopyProblem("/tmp/none.app", { run: (tool, args) => (args[0] === "-dvv" ? { ...signed, status: 1 } : signed) }), /couldn't read .*signature \(1\)/);
  assert.match(benchCopyProblem("/tmp/none.app", { run: (tool, args) => (args[0] === "-dvv" ? { ...signed, stderr: `Signature=adhoc\nIdentifier=${BENCH_BUNDLE_ID}.other\n` } : signed) }), /isn't signed as/);
  assert.match(benchCopyProblem("/tmp/none.app", { run: (tool, args) => (args[0] === "-dvv" ? { ...signed, stderr: `Identifier=${BENCH_BUNDLE_ID}\nAuthority=Developer ID Application: X\n` } : signed) }), /isn't signed ad hoc/);
  assert.match(benchCopyProblem("/tmp/none.app", { run: (tool, args) => (args[0] === "-d" ? { ...signed, status: 1 } : signed) }), /couldn't read .*entitlements/);
});

const child = (dir, app, body) =>
  spawnSync(process.execPath, ["--input-type=module", "-e", `const { prepareApp, INJECTION_ENTITLEMENTS } = await import(${JSON.stringify(join(here, "app-copy.mjs"))}); const [dir, app] = process.argv.slice(1); ${body}`, dir, app], { encoding: "utf8", timeout: 60000 });

macTest("a bench copy is deleted when the process exits", () => {
  const { dir, app } = fakeApp();
  const ran = child(join(dir, "out"), app, "process.stdout.write(prepareApp(app, dir, { entitlements: INJECTION_ENTITLEMENTS }));");
  assert.equal(ran.status, 0, ran.stderr);
  assert.match(ran.stdout, /Ardia\.app$/);
  assert.equal(existsSync(ran.stdout), false);
  assert.equal(existsSync(join(dir, "out/entitlements.plist")), false);
});

macTest("a bench copy is deleted when the process is stopped by a signal, and the signal still ends it", () => {
  const { dir, app } = fakeApp();
  const ran = child(join(dir, "out"), app, "process.stdout.write(prepareApp(app, dir, { entitlements: INJECTION_ENTITLEMENTS })); process.kill(process.pid, 'SIGTERM'); setTimeout(() => {}, 10000);");
  assert.equal(ran.signal, "SIGTERM");
  assert.match(ran.stdout, /Ardia\.app$/);
  assert.equal(existsSync(ran.stdout), false);
});

macTest("a caller with its own signal handler gets to run it, and the copy is deleted when it exits", () => {
  const { dir, app } = fakeApp();
  const ran = child(join(dir, "out"), app, "const copy = prepareApp(app, dir, { entitlements: INJECTION_ENTITLEMENTS }); process.stdout.write(copy); const { existsSync } = await import('node:fs'); process.on('SIGTERM', () => { process.stderr.write(existsSync(copy) ? 'still there' : 'gone early'); process.exit(3); }); process.kill(process.pid, 'SIGTERM'); setTimeout(() => {}, 10000);");
  assert.equal(ran.status, 3);
  assert.match(ran.stderr, /still there$/);
  assert.equal(existsSync(ran.stdout), false);
});

macTest("keep: true still deletes a copy whose preparation failed partway", () => {
  const { dir, app } = fakeApp();
  const missing = join(dir, "no-such.jsbundle");
  const ran = child(join(dir, "out"), app, `try { prepareApp(app, dir, { bundle: ${JSON.stringify(missing)}, entitlements: INJECTION_ENTITLEMENTS, keep: true }); } catch (error) { process.stderr.write(error.code ?? error.message); process.exitCode = 4; }`);
  assert.equal(ran.status, 4);
  assert.match(ran.stderr, /ENOENT/);
  assert.equal(existsSync(join(dir, "out/Ardia.app")), false);
});

macTest("a SIGHUP deletes the copy too", () => {
  const { dir, app } = fakeApp();
  const ran = child(join(dir, "out"), app, "process.stdout.write(prepareApp(app, dir, { entitlements: INJECTION_ENTITLEMENTS })); process.kill(process.pid, 'SIGHUP'); setTimeout(() => {}, 10000);");
  assert.equal(ran.signal, "SIGHUP");
  assert.equal(existsSync(ran.stdout), false);
});

macTest("keep: true leaves the copy for a later run", () => {
  const { dir, app } = fakeApp();
  const ran = child(join(dir, "out"), app, "process.stdout.write(prepareApp(app, dir, { entitlements: INJECTION_ENTITLEMENTS, keep: true }));");
  assert.equal(ran.status, 0, ran.stderr);
  assert.equal(existsSync(ran.stdout), true);
  assert.match(signature(ran.stdout), /^Signature=adhoc$/m);
});

test("signingIdentity only falls back to ad-hoc when codesign succeeds without an Authority", () => {
  assert.equal(identityFromCodesign({ status: 0, stderr: "Executable=/x\nAuthority=Developer ID Application: Ardia (ABC)\nAuthority=Apple Root CA\n" }), "Developer ID Application: Ardia (ABC)");
  assert.equal(identityFromCodesign({ status: 0, stderr: "Executable=/x\nSignature=adhoc\n" }), "-");
  assert.throws(() => identityFromCodesign({ status: null, signal: "SIGTERM", error: Object.assign(new Error("spawnSync codesign ETIMEDOUT"), { code: "ETIMEDOUT" }), stderr: "" }, "/b/A.app"), /could not read \/b\/A\.app's signature: ETIMEDOUT/);
  assert.throws(() => identityFromCodesign({ status: 1, stderr: "/b/A.app: code object is not signed at all\n" }, "/b/A.app"), /exited 1: \/b\/A\.app: code object is not signed at all/);
  assert.throws(() => identityFromCodesign({ status: null, signal: "SIGKILL", stderr: "" }), /exited SIGKILL/);
});
