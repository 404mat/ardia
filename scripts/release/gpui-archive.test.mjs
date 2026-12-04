import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, mkdirSync, writeFileSync, readFileSync, copyFileSync, chmodSync, realpathSync, rmSync, statSync } from "node:fs";
import { tmpdir } from "node:os";
import { join, dirname } from "node:path";
import { fileURLToPath } from "node:url";
import test from "node:test";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const archive = join(root, "scripts/release/gpui-archive.sh");
const PLUGINS = "apps/browser/official-plugins.json";
const onMac = { skip: process.platform !== "darwin" && "gpui-archive.sh archives a macOS bundle and runs only on macOS" };

function fakePort() {
  const tree = realpathSync(mkdtempSync(join(tmpdir(), "gpui-archive-port-")));
  mkdirSync(join(tree, "crates/ardia-app/resources"), { recursive: true });
  mkdirSync(join(tree, "scripts"), { recursive: true });
  mkdirSync(dirname(join(tree, PLUGINS)), { recursive: true });
  writeFileSync(join(tree, "crates/ardia-app/Cargo.toml"), "[package]\nname = \"ardia-app\"\n");
  writeFileSync(join(tree, "crates/ardia-app/resources/Ardia.entitlements"), `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict/></plist>`);
  copyFileSync(join(root, PLUGINS), join(tree, PLUGINS));
  writeFileSync(join(tree, "rust-toolchain.toml"), "[toolchain]\nchannel = \"1.100.0\"\n");
  writeFileSync(join(tree, "scripts/build-gpui-macos.sh"), `#!/usr/bin/env bash\npwd -P > ${JSON.stringify(join(tree, "built-from"))}\nprintf "%s\\n" "$@" > ${JSON.stringify(join(tree, "built-with"))}\necho "error[E0658]: the reason the build failed"\nexit 1\n`);
  chmodSync(join(tree, "scripts/build-gpui-macos.sh"), 0o755);
  return tree;
}

function runTool(cmd, args, opts = {}) {
  const result = spawnSync(cmd, args, { encoding: "utf8", ...opts });
  assert.equal(result.status, 0, `${cmd} ${args.join(" ")} failed:\n${result.stderr}\n${result.stdout}`);
  return result.stdout;
}

function compileMachO(dir, name, source, extraFlags = []) {
  const src = join(dir, `${name}.c`);
  const out = join(dir, name);
  writeFileSync(src, source);
  runTool("cc", ["-g", "-O0", ...extraFlags, "-o", out, src]);
  rmSync(src, { force: true });
  return out;
}

test("the port is built from its own checkout, where rustup reads its toolchain pin, and a failure shows the compiler's error", () => {
  const tree = fakePort();
  const dist = mkdtempSync(join(tmpdir(), "gpui-archive-dist-"));
  const result = spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", join(dist, "target"), "0.2.50-nightly.1", "142", "nightly", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree },
  });
  assert.notEqual(result.status, 0);
  assert.equal(readFileSync(join(tree, "built-from"), "utf8").trim(), tree, result.stderr);
  assert.match(result.stderr, /error\[E0658\]: the reason the build failed/);
  assert.match(result.stderr, /the GPUI app didn't build/);
});

test("release archives build the port with release branding, never the dev build's name and icon", () => {
  const tree = fakePort();
  const dist = mkdtempSync(join(tmpdir(), "gpui-archive-dist-"));
  spawnSync("bash", [archive, dist, "/nonexistent/Chromium Framework.framework", join(dist, "target"), "0.2.50", "143", "stable", "14.0"], {
    cwd: root,
    encoding: "utf8",
    env: { ...process.env, GPUI_TREE: tree },
  });
  const args = readFileSync(join(tree, "built-with"), "utf8").trim().split("\n");
  const brand = args.indexOf("--brand");
  assert.ok(brand >= 0, `the bundler ran with ${args.join(" ")}`);
  assert.equal(args[brand + 1], "release");
});

test("release archives strip Ardia and ArdiaPluginHost after capturing dSYM and preserve UUID and codesign", onMac, (t) => {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "gpui-archive-strip-")));
  t.after(() => rmSync(work, { recursive: true, force: true }));

  const tree = fakePort();
  t.after(() => rmSync(tree, { recursive: true, force: true }));

  const dist = join(work, "dist");
  const target = join(work, "target");
  const releaseDir = join(target, "release");
  const fakeBin = join(work, "bin");
  mkdirSync(dist, { recursive: true });
  mkdirSync(releaseDir, { recursive: true });
  mkdirSync(fakeBin, { recursive: true });

  const ardiaBin = compileMachO(
    releaseDir,
    "ardia",
    `static int helper_symbol_for_strip_test(int x) { return x * 3 + 7; }\nint main(void) { return helper_symbol_for_strip_test(0) - 7; }\n`,
  );
  const hostBin = compileMachO(
    releaseDir,
    "ardia-plugin-host",
    `static int host_helper_symbol_for_strip_test(int x) { return x + 1; }\nint main(void) { return host_helper_symbol_for_strip_test(-1); }\n`,
  );
  runTool("dsymutil", [ardiaBin, "-o", join(releaseDir, "ardia.dSYM")]);
  const unstrippedArdiaSize = statSync(ardiaBin).size;
  const unstrippedHostSize = statSync(hostBin).size;

  const sparkleRoot = join(work, "sparkle-src");
  const sparkleVer = join(sparkleRoot, "Sparkle.framework/Versions/B");
  mkdirSync(join(sparkleVer, "Resources"), { recursive: true });
  const sparkleMachO = compileMachO(sparkleVer, "Sparkle", `int sparkle_stub(void) { return 0; }\n`, ["-dynamiclib"]);
  writeFileSync(
    join(sparkleVer, "Resources/Info.plist"),
    `<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>org.sparkle-project.Sparkle</string><key>CFBundleExecutable</key><string>Sparkle</string><key>CFBundlePackageType</key><string>FMWK</string><key>CFBundleVersion</key><string>2061</string></dict></plist>`,
  );
  runTool("ln", ["-s", "B", join(sparkleRoot, "Sparkle.framework/Versions/Current")]);
  runTool("ln", ["-s", "Versions/Current/Sparkle", join(sparkleRoot, "Sparkle.framework/Sparkle")]);
  runTool("ln", ["-s", "Versions/Current/Resources", join(sparkleRoot, "Sparkle.framework/Resources")]);
  runTool("codesign", ["--force", "--sign", "-", sparkleMachO]);
  runTool("codesign", ["--force", "--sign", "-", join(sparkleRoot, "Sparkle.framework")]);
  const sparkleTar = join(work, "Sparkle-stub.tar.xz");
  runTool("tar", ["-cJf", sparkleTar, "-C", sparkleRoot, "Sparkle.framework"]);

  const archiveSrc = readFileSync(archive, "utf8");
  const shaMatch = archiveSrc.match(/^sparkle_sha=([0-9a-f]{64})$/m);
  assert.ok(shaMatch, "gpui-archive.sh pins sparkle_sha");
  const fakeShasum = join(fakeBin, "shasum");
  writeFileSync(fakeShasum, `#!/usr/bin/env bash\necho "${shaMatch[1]}  $3"\n`);
  chmodSync(fakeShasum, 0o755);

  writeFileSync(
    join(tree, "scripts/build-gpui-macos.sh"),
    `#!/usr/bin/env bash
set -euo pipefail
out=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --out) out="$2"; shift 2 ;;
    *) shift ;;
  esac
done
app="$out/Ardia.app/Contents"
mkdir -p "$app/MacOS" "$app/Helpers" "$app/Resources/Extensions/ublock" "$app/Resources/ContentRules" "$app/Resources/HSTS" "$app/Frameworks/Chromium Framework.framework/Versions/A/Resources"
cp "$CARGO_TARGET_DIR/release/ardia" "$app/MacOS/ardia"
cp "$CARGO_TARGET_DIR/release/ardia-plugin-host" "$app/Helpers/ardia-plugin-host"
printf '{}' > "$app/Resources/Extensions/ublock/manifest.json"
printf '{}' > "$app/Resources/ContentRules/rulesets.json"
cp "$CARGO_TARGET_DIR/release/ardia-plugin-host" "$app/Frameworks/Chromium Framework.framework/Versions/A/Chromium Framework"
cat > "$app/Frameworks/Chromium Framework.framework/Versions/A/Resources/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>org.chromium.Chromium.framework</string>
<key>CFBundleExecutable</key><string>Chromium Framework</string>
<key>CFBundlePackageType</key><string>FMWK</string>
<key>CFBundleVersion</key><string>1.0</string>
</dict></plist>
PLIST
ln -s A "$app/Frameworks/Chromium Framework.framework/Versions/Current"
ln -s "Versions/Current/Chromium Framework" "$app/Frameworks/Chromium Framework.framework/Chromium Framework"
ln -s Versions/Current/Resources "$app/Frameworks/Chromium Framework.framework/Resources"
cat > "$app/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleIdentifier</key><string>com.ardia.browser</string>
<key>CFBundleExecutable</key><string>ardia</string>
<key>CFBundlePackageType</key><string>APPL</string>
</dict></plist>
PLIST
codesign --force --sign - "$app/Frameworks/Chromium Framework.framework"
codesign --force --sign - "$app/Helpers/ardia-plugin-host"
codesign --force --sign - "$app/MacOS/ardia"
`,
  );
  chmodSync(join(tree, "scripts/build-gpui-macos.sh"), 0o755);

  const result = spawnSync(
    "bash",
    [archive, dist, "/nonexistent/Chromium Framework.framework", target, "0.2.50-nightly.5", "146", "nightly", "14.0"],
    {
      cwd: root,
      encoding: "utf8",
      env: {
        ...process.env,
        GPUI_TREE: tree,
        SPARKLE_TARBALL: sparkleTar,
        PATH: `${fakeBin}:${process.env.PATH}`,
      },
    },
  );
  assert.equal(result.status, 0, `${result.stderr}\n${result.stdout}`);

  const archivedApp = join(dist, "Ardia.xcarchive/Products/Applications/Ardia.app");
  const archivedArdia = join(archivedApp, "Contents/MacOS/Ardia");
  const archivedHost = join(archivedApp, "Contents/Helpers/ArdiaPluginHost");
  const archivedDsym = join(dist, "Ardia.xcarchive/dSYMs/Ardia.app.dSYM/Contents/Resources/DWARF/Ardia");
  const archivedHostDsym = join(dist, "Ardia.xcarchive/dSYMs/ArdiaPluginHost.dSYM/Contents/Resources/DWARF/ArdiaPluginHost");

  assert.ok(statSync(archivedArdia).size < unstrippedArdiaSize, "archived Ardia should be smaller after stripping");
  assert.ok(statSync(archivedHost).size < unstrippedHostSize, "archived ArdiaPluginHost should be smaller after stripping");

  const nmArdia = runTool("nm", ["-a", archivedArdia]);
  assert.doesNotMatch(nmArdia, /helper_symbol_for_strip_test/);
  const nmHost = runTool("nm", ["-a", archivedHost]);
  assert.doesNotMatch(nmHost, /host_helper_symbol_for_strip_test/);

  const binaryUuid = runTool("dwarfdump", ["--uuid", archivedArdia]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  const dsymUuid = runTool("dwarfdump", ["--uuid", archivedDsym]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  assert.ok(binaryUuid, "stripped Ardia keeps its Mach-O UUID");
  assert.equal(binaryUuid, dsymUuid, "stripped Ardia UUID still matches Ardia.app.dSYM");

  const hostBinaryUuid = runTool("dwarfdump", ["--uuid", archivedHost]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  const hostDsymUuid = runTool("dwarfdump", ["--uuid", archivedHostDsym]).match(/UUID:\s+([0-9A-F-]+)/)?.[1];
  assert.ok(hostBinaryUuid, "stripped ArdiaPluginHost keeps its Mach-O UUID");
  assert.equal(hostBinaryUuid, hostDsymUuid, "stripped ArdiaPluginHost UUID still matches ArdiaPluginHost.dSYM");

  const nmHostDsym = runTool("nm", ["-a", archivedHostDsym]);
  assert.match(nmHostDsym, /host_helper_symbol_for_strip_test/, "archived ArdiaPluginHost.dSYM retains helper symbols");

  const packSymbols = join(root, "scripts/lib/pack-symbols.sh");
  const packedArchive = join(work, "Ardia-symbols.tar.xz");
  const packedUuids = join(work, "Ardia-uuids.txt");
  runTool("bash", [packSymbols, "--app", archivedApp, join(dist, "Ardia.xcarchive/dSYMs"), packedArchive, packedUuids]);
  const uuidRows = readFileSync(packedUuids, "utf8");
  assert.match(uuidRows, new RegExp(`^${binaryUuid.toLowerCase()}\\t\\S+\\tArdia\\.app\\.dSYM/Contents/Resources/DWARF/Ardia$`, "m"));
  assert.match(uuidRows, new RegExp(`^${hostBinaryUuid.toLowerCase()}\\t\\S+\\tArdiaPluginHost\\.dSYM/Contents/Resources/DWARF/ArdiaPluginHost$`, "m"));
  const tarMembers = runTool("tar", ["-tJf", packedArchive]);
  assert.match(tarMembers, /Ardia\.app\.dSYM\/Contents\/Resources\/DWARF\/Ardia/);
  assert.match(tarMembers, /ArdiaPluginHost\.dSYM\/Contents\/Resources\/DWARF\/ArdiaPluginHost/);

  assert.equal(statSync(ardiaBin).size, unstrippedArdiaSize, "target/release/ardia remains unstripped for GPUI_SKIP_BUILD re-runs");
  assert.equal(statSync(hostBin).size, unstrippedHostSize, "target/release/ardia-plugin-host remains unstripped for GPUI_SKIP_BUILD re-runs");
});
