import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { chmodSync, copyFileSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";
import { endGroup } from "../lib/end-group.mjs";

const repo = join(dirname(fileURLToPath(import.meta.url)), "../..");
const SCRIPT = "scripts/mobile/build-android-core.sh";
const COPIED = [SCRIPT, "scripts/lib/cargo-path.sh", "scripts/ci/rustup.sh", "mobile/core/android/core.properties", "mobile/core/android/uniffi.toml"];
const HOST_RUST_ENV = new Set(["CARGO_HOME", "RUSTUP_HOME", "RUSTUP_TOOLCHAIN", "RUSTC", "RUSTC_WRAPPER", "CARGO", "HOMEBREW_PREFIX"]);
const onUnix = { skip: process.platform === "win32" && "the Android core builds only on macOS and Linux" };

const FAKE_CARGO = String.raw`#!/bin/bash
step="$1"
triple=""
previous=""
for argument in "$@"; do
  if [[ "$previous" == --target ]]; then triple="$argument"; fi
  previous="$argument"
done
if [[ "$step" == rustc && -n "$triple" ]]; then step=abi; fi
printf '%s %s\n' "$BUILD_LABEL" "$step" >>"$MARKERS/log"
printf '%s|%s|%s|%s\n' "$step" "$RUSTFLAGS" "$SOURCE_DATE_EPOCH" "$(env | sed -n 's/^CFLAGS_[a-z0-9_]*=//p')" >>"$MARKERS/flags"
printf '%s\n' "$$" >"$MARKERS/$BUILD_LABEL.$step.pid"
if [[ "$HOLD_AT" == "$step" ]]; then
  if [[ -n "$FAIL_AT" ]]; then
    sleep 60 &
    printf '%s\n' "$!" >"$MARKERS/$BUILD_LABEL.compiler.part"
    mv "$MARKERS/$BUILD_LABEL.compiler.part" "$MARKERS/$BUILD_LABEL.compiler.pid"
  fi
  while [[ ! -e "$MARKERS/$BUILD_LABEL.release" ]] && (( SECONDS < 60 )); do
    sleep 0.02
  done
fi
if [[ "$FAIL_AT" == "$step" ]]; then
  while [[ -n "$HOLD_AT" && ! -e "$MARKERS/$BUILD_LABEL.compiler.pid" ]] && (( SECONDS < 60 )); do sleep 0.02; done
  echo "fake $step failure" >&2
  exit 101
fi
case "$step" in
  abi)
    built="$CARGO_TARGET_DIR/$triple/mobile"
    mkdir -p "$built"
    echo "$BUILD_LABEL" >"$built/libardia_mobile.so"
    echo "$built/libardia_mobile.so:$INPUTS" >"$built/libardia_mobile.d"
    ;;
  tree) echo "mobile v0.1.0 ($PWD/crates/mobile)" ;;
  rustc)
    case "$(uname -s)" in Darwin) name=libardia_mobile.dylib ;; *) name=libardia_mobile.so ;; esac
    lib="$CARGO_TARGET_DIR/debug/$name"
    mkdir -p "$CARGO_TARGET_DIR/debug"
    echo "$BUILD_LABEL" >"$lib"
    echo "$lib:$INPUTS" >"$CARGO_TARGET_DIR/debug/libardia_mobile.d"
    printf '{"reason":"compiler-artifact","target":{"name":"ardia_mobile"},"filenames":["%s"]}\n' "$lib"
    ;;
  run)
    while (($#)) && [[ "$1" != --out-dir ]]; do shift; done
    mkdir -p "$2/com/ardia/mobile"
    echo "class Core" >"$2/com/ardia/mobile/ardia_mobile.kt"
    ;;
esac
`;

function writeTool(file, body) {
  mkdirSync(dirname(file), { recursive: true });
  writeFileSync(file, body);
  chmodSync(file, 0o755);
}

async function until(what, condition, ms = 15000) {
  const deadline = Date.now() + ms;
  while (Date.now() < deadline) {
    const value = condition();
    if (value) return value;
    await new Promise((resolve) => setTimeout(resolve, 20));
  }
  assert.fail(`timed out waiting for ${what}`);
}

function alive(pid) {
  try {
    process.kill(pid, 0);
    return true;
  } catch {
    return false;
  }
}

function sandbox(t, { script, folder = "checkout", target, inputs = [] } = {}) {
  const work = realpathSync(mkdtempSync(join(tmpdir(), "android-core-lock-")));
  const checkout = join(work, folder);
  for (const file of COPIED) {
    mkdirSync(dirname(join(checkout, file)), { recursive: true });
    copyFileSync(join(repo, file), join(checkout, file));
  }
  if (script) writeFileSync(join(checkout, SCRIPT), script);
  chmodSync(join(checkout, SCRIPT), 0o755);
  for (const file of ["Cargo.toml", "Cargo.lock", "rust-toolchain.toml", "crates/mobile/src/lib.rs"]) {
    mkdirSync(dirname(join(checkout, file)), { recursive: true });
    writeFileSync(join(checkout, file), "");
  }
  const bin = join(work, "bin");
  writeTool(join(bin, "cargo"), FAKE_CARGO);
  writeTool(join(bin, "rustc"), '#!/bin/bash\necho "rustc 1.0.0 (fake)"\n');
  writeTool(join(bin, "rustup"), `#!/bin/bash\n[[ "$1" == which ]] && echo "${bin}/$2"\nexit 0\n`);
  const ndk = join(work, "ndk");
  writeTool(join(ndk, "toolchains/llvm/prebuilt", process.platform === "darwin" ? "darwin-x86_64" : "linux-x86_64", "bin/clang"), "#!/bin/bash\nexit 0\n");
  writeFileSync(join(ndk, "source.properties"), `Pkg.Revision = ${/^ndkVersion=(.+)$/m.exec(readFileSync(join(repo, "mobile/core/android/core.properties"), "utf8"))[1]}\n`);
  const markers = join(work, "markers");
  const scratch = join(work, "tmp");
  const home = join(work, "home");
  for (const dir of [markers, scratch, home]) mkdirSync(dir, { recursive: true });
  const hostEnv = Object.fromEntries(Object.entries(process.env).filter(([name]) => !HOST_RUST_ENV.has(name)));
  const module = join(checkout, "mobile/core/android");
  const builds = [];
  const box = {
    checkout,
    module,
    work,
    lock: join(module, ".core.lockf"),
    log: () => (existsSync(join(markers, "log")) ? readFileSync(join(markers, "log"), "utf8").trim().split("\n") : []),
    flags: () => readFileSync(join(markers, "flags"), "utf8").trim().split("\n").map((line) => line.split("|")),
    build(label, { holdAt = "", failAt = "", args = ["--host-only"] } = {}) {
      const child = spawn(join(checkout, SCRIPT), args, {
        cwd: checkout,
        detached: true,
        stdio: ["ignore", "pipe", "pipe"],
        env: {
          ...hostEnv,
          HOME: home,
          PATH: `${bin}:${process.env.PATH}`,
          CARGO_TARGET_DIR: target ? join(checkout, target) : join(work, "target"),
          INPUTS: inputs.map((path) => ` ${join(checkout, path)}`).join(""),
          TMPDIR: scratch,
          MARKERS: markers,
          BUILD_LABEL: label,
          HOLD_AT: holdAt,
          FAIL_AT: failAt,
          RUSTFLAGS: "",
          ARDIA_MOBILE_PROFILE: "mobile",
          ANDROID_NDK_HOME: ndk,
          RUST_TOOLCHAIN_RETRY_DELAYS: "",
        },
      });
      let stdout = "";
      let stderr = "";
      child.stdout.on("data", (chunk) => (stdout += chunk));
      child.stderr.on("data", (chunk) => (stderr += chunk));
      const exited = new Promise((resolve) => child.on("exit", (code, signal) => resolve({ code, signal })));
      const closed = new Promise((resolve) => child.on("close", (code, signal) => resolve({ code, signal, stdout, stderr })));
      const handle = { label, child, exited, closed, stderr: () => stderr };
      builds.push(handle);
      return handle;
    },
    release(label) {
      writeFileSync(join(markers, `${label}.release`), "");
    },
    stepPid(label, step) {
      const file = join(markers, `${label}.${step}.pid`);
      return existsSync(file) ? Number(readFileSync(file, "utf8").trim()) : 0;
    },
    labels() {
      const log = join(markers, "log");
      return existsSync(log) ? readFileSync(log, "utf8").trim().split("\n").map((line) => line.split(" ")[0]) : [];
    },
  };
  t.after(async () => {
    for (const { child } of builds) await endGroup(child);
    rmSync(work, { recursive: true, force: true });
  });
  return box;
}

async function finishes(handle, ms = 15000) {
  let timer;
  const result = await Promise.race([
    handle.closed,
    new Promise((resolve) => (timer = setTimeout(() => resolve(null), ms))),
  ]);
  clearTimeout(timer);
  if (!result) {
    handle.child.kill("SIGKILL");
    assert.fail(`build ${handle.label} still ran after ${ms} ms: ${handle.stderr()}`);
  }
  assert.equal(result.code, 0, `build ${handle.label} failed: ${result.stderr}`);
  return result;
}

function contiguous(labels) {
  const seen = [];
  for (const label of labels) {
    if (seen.at(-1) === label) continue;
    assert.ok(!seen.includes(label), `build ${label} ran again after another build started: ${labels.join(" ")}`);
    seen.push(label);
  }
  return seen;
}

for (const holdAt of ["tree", "rustc", "run"]) {
  test(`a SIGKILLed build frees the lock at once, even while its cargo ${holdAt} outlives it (#12208)`, onUnix, async (t) => {
    const box = sandbox(t);
    const first = box.build("a", { holdAt });
    const orphan = await until(`build a to reach cargo ${holdAt}`, () => box.stepPid("a", holdAt));
    first.child.kill("SIGKILL");
    await first.exited;
    assert.ok(alive(orphan), `build a's cargo ${holdAt} should still be running`);

    const nextBuild = box.build("b");
    const next = await finishes(nextBuild);
    assert.doesNotMatch(next.stderr, /waiting for another Android core build/);
    assert.match(next.stdout, /^built /m);
    assert.ok(existsSync(box.lock), "the lock file stays in the checkout so a waiter never locks a fresh inode");
    assert.equal(readFileSync(box.lock, "utf8").trim(), String(nextBuild.child.pid));
  });
}

test("a .core.lock folder an older build left behind is ignored, even naming a live pid (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  mkdirSync(join(box.module, ".core.lock"));
  writeFileSync(join(box.module, ".core.lock/pid"), `${process.pid}\n`);
  writeFileSync(join(box.module, ".core.lock.break"), "");
  const result = await finishes(box.build("a"), 8000);
  assert.doesNotMatch(result.stderr, /waiting for another Android core build/);
  assert.match(result.stdout, /^built /m);
});

test("a pidless .core.lock folder fresh from a killed build is ignored without a grace wait (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  mkdirSync(join(box.module, ".core.lock"));
  const started = Date.now();
  const result = await finishes(box.build("a"), 8000);
  assert.doesNotMatch(result.stderr, /waiting for another Android core build/);
  assert.ok(Date.now() - started < 8000);
});

test("a symlink at the lock path is refused and its target is never created or truncated (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const precious = join(box.work, "precious.txt");
  writeFileSync(precious, "keep me\n");
  symlinkSync(precious, box.lock);
  const refused = await box.build("a").closed;
  assert.equal(refused.code, 1, refused.stderr);
  assert.match(refused.stderr, /refusing the Android core build lock .*\.core\.lockf: it isn't a regular file/);
  assert.equal(readFileSync(precious, "utf8"), "keep me\n");
  assert.deepEqual(box.labels(), [], "nothing builds without the lock");

  rmSync(box.lock);
  const missing = join(box.work, "planted.txt");
  symlinkSync(missing, box.lock);
  const dangling = await box.build("b").closed;
  assert.equal(dangling.code, 1, dangling.stderr);
  assert.ok(!existsSync(missing), "a dangling symlink's target is never created");
  assert.ok(lstatSync(box.lock).isSymbolicLink());

  rmSync(box.lock);
  mkdirSync(box.lock);
  const folder = await box.build("c").closed;
  assert.equal(folder.code, 1, folder.stderr);
  assert.match(folder.stderr, /it isn't a regular file/);
});

test("a second build waits for a live one and runs only after it finishes (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const first = box.build("a", { holdAt: "tree" });
  await until("build a to take the lock", () => box.stepPid("a", "tree"));
  const second = box.build("b");
  await until("build b to wait on the lock", () => /waiting for another Android core build \(pid (\d+)\)/.exec(second.stderr()));
  assert.match(second.stderr(), new RegExp(`waiting for another Android core build \\(pid ${first.child.pid}\\) under ${box.lock.replace(/[.]/g, "\\.")}`));
  assert.equal(box.stepPid("b", "tree"), 0, "build b must not start while build a holds the lock");
  box.release("a");
  await finishes(first);
  await finishes(second);
  assert.deepEqual(contiguous(box.labels()), ["a", "b"]);
});

test("parallel builds of one checkout never overlap (#12208)", onUnix, async (t) => {
  const box = sandbox(t);
  const labels = ["a", "b", "c", "d", "e", "f"];
  const builds = labels.map((label) => box.build(label));
  for (const handle of builds) await finishes(handle, 30000);
  assert.deepEqual(contiguous(box.labels()).sort(), labels);
});

test("a checkout path is plain text, so any change to a crate or another input still rebuilds (#17937)", onUnix, async (t) => {
  for (const folder of ["checkout", "a|b", "a.b[c]*+^$d", "a(b)&c"]) {
    const box = sandbox(t, { folder, target: "out.d", inputs: ["out-d/words.txt", "out.d/debug/made.rs"] });
    const words = join(box.checkout, "out-d/words.txt");
    mkdirSync(dirname(words), { recursive: true });
    writeFileSync(words, "one");
    await finishes(box.build("a"));
    assert.equal(readFileSync(join(box.module, "core/stamps/inputs"), "utf8"), "out-d/words.txt\n", folder);
    assert.match((await finishes(box.build("b"))).stdout, /up to date/, folder);
    for (const [label, file] of [["c", join(box.checkout, "crates/mobile/src/lib.rs")], ["d", words]]) {
      writeFileSync(file, `changed for ${label}`);
      assert.doesNotMatch((await finishes(box.build(label))).stdout, /up to date/, `${folder}: ${file} changed`);
      assert.match((await finishes(box.build(`${label}2`))).stdout, /up to date/, folder);
    }
  }
});

const EVERYTHING = ["--abi", "arm64-v8a,x86_64", "--host"];

test("only the shipped ABI libraries get the reproducible-path flags, so the host builds reuse a plain target/debug (#20362)", onUnix, async (t) => {
  const box = sandbox(t);
  await finishes(box.build("a", { args: EVERYTHING }));
  const flags = box.flags();
  const abi = flags.filter(([step]) => step === "abi");
  assert.equal(abi.length, 2);
  for (const [, rustflags, epoch, cflags] of abi) {
    assert.ok(rustflags.includes(`--remap-path-prefix=${box.checkout}=/ardia`), rustflags);
    assert.match(rustflags, /--remap-path-prefix=\S+=\/cargo/);
    assert.equal(epoch, "0");
    for (const to of ["/ndk", "/cargo", "/target", "/ardia"]) assert.match(cflags, new RegExp(`-ffile-prefix-map=\\S+=${to}(\\s|$)`));
  }
  const host = flags.filter(([step]) => ["rustc", "build", "run"].includes(step));
  assert.deepEqual(host.map(([step, rustflags]) => [step, rustflags]).sort(), [["build", ""], ["run", ""], ["rustc", ""]]);
  for (const file of ["jniLibs/arm64-v8a/libardia_mobile.so", "jniLibs/x86_64/libardia_mobile.so", "kotlin/com/ardia/mobile/ardia_mobile.kt", "stamps/host"]) {
    assert.ok(existsSync(join(box.module, "core", file)), file);
  }
  assert.match((await finishes(box.build("b", { args: EVERYTHING }))).stdout, /up to date/);
});

test("the ABIs, the host library and uniffi-bindgen build beside each other (#20362)", onUnix, async (t) => {
  for (const holdAt of ["abi", "rustc", "build"]) {
    const box = sandbox(t);
    const build = box.build("a", { args: EVERYTHING, holdAt });
    await until(`every part to start while ${holdAt} is held`, () => ["abi", "rustc", "build"].every((step) => box.stepPid("a", step)));
    assert.ok(!box.log().includes("a run"), "the bindings wait for the library they read");
    box.release("a");
    await finishes(build);
  }
});

test("a failed ABI build stops the host build beside it, and a failed host build fails the script (#20362)", onUnix, async (t) => {
  const box = sandbox(t);
  for (const holdAt of ["rustc", "build"]) {
    const build = box.build(`abi-${holdAt}`, { args: EVERYTHING, holdAt, failAt: "abi" });
    assert.notEqual((await build.exited).code, 0);
    for (const step of [holdAt, "compiler"]) {
      const pid = box.stepPid(`abi-${holdAt}`, step);
      assert.ok(pid > 0, step);
      await until(`the ${step} process of cargo ${holdAt} to stop`, () => !alive(pid), 5000);
    }
    assert.match((await build.closed).stderr, /fake abi failure/);
  }
  for (const failAt of ["rustc", "build"]) {
    const result = await box.build(`host-${failAt}`, { args: EVERYTHING, failAt }).closed;
    assert.equal(result.code, 1, result.stderr);
    assert.match(result.stderr, /the host library or uniffi-bindgen didn't build/);
    assert.ok(!existsSync(join(box.module, "core/stamps/host")));
  }
});

test("every long cargo or rustup step closes the lock fd so an orphan never holds the lock", () => {
  const script = readFileSync(join(repo, SCRIPT), "utf8");
  assert.doesNotMatch(script, /\$\(source_hash\)/);
  for (const part of ["build_host_library", "build_bindgen"]) assert.match(script, new RegExp(`^${part}\\(\\) \\{\\n  exec 9<&-\\n`, "m"));
  for (const line of script.split("\n").filter((text) => /scripts\/ci\/rustup\.sh target add|-Wl,-soname,libardia_mobile\.so|--out-dir "\$work\/kotlin"/.test(text))) {
    assert.match(line, /9<&-$/, line);
  }
  assert.doesNotMatch(script, /\.core\.lock(?!f)|\/tmp\/ardia-android-core/);
  assert.doesNotMatch(script, /(?<![<\d])>{1,2}\s*"\$lock"/, "the pid goes through the locked fd, never a reopened path");
});
