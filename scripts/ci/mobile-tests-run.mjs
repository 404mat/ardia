import { spawnSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";
import { join, posix } from "node:path";
import { fileURLToPath } from "node:url";

export const REPO = fileURLToPath(new URL("../../", import.meta.url));
export const SHARED = existsSync(join(REPO, "mobile/shared")) ? "mobile/shared" : "packages/phone";
export const MANIFEST = SHARED + "/android/test-modules.json";
export const SHARED_TESTS = SHARED + "/android/src/test/java/";
const SETTINGS = "apps/android/settings.gradle.kts";
const GRADLE_ROOT = "apps/android";

export function repository(root = REPO) {
  const listed = spawnSync("git", ["ls-files", "-z", "--cached", "--others", "--exclude-standard"], { cwd: root, encoding: "utf8", maxBuffer: 1 << 28 });
  if (listed.status !== 0) throw new Error(listed.stderr);
  const texts = new Map();
  return {
    files: listed.stdout.split("\0").filter(Boolean),
    read(path) {
      if (!texts.has(path)) texts.set(path, readFileSync(join(root, path), "utf8"));
      return texts.get(path);
    },
  };
}

export const isKotlinTest = (path) => /\/src\/(?:test|androidTest)\w*\/.*\.kt$/.test(path);
export const isSwiftTest = (path) => /\/Tests\/[^/]+\/.*\.swift$/.test(path);

const matcher = (glob) => new RegExp(
  `^${glob
    .replace(/[.+?^${}()|[\]\\]/g, "\\$&")
    .replace(/\*\*\//g, "\x01")
    .replace(/\*\*/g, "\x02")
    .replace(/\*/g, "[^/]*")
    .replace(/\x01/g, "(?:.*/)?")
    .replace(/\x02/g, ".*")}$`,
);

function commandLines({ files, read }) {
  return files
    .filter((path) => /^\.github\/actions\/[^/]+\/action\.yml$/.test(path) || /^\.github\/workflows\/[^/]+\.ya?ml$/.test(path))
    .flatMap((path) => read(path).replace(/\\\n\s*/g, " ").split("\n"))
    .filter((line) => !/^\s*(?:#|- ")/.test(line));
}

function gradleModules({ read }) {
  const settings = read(SETTINGS);
  const moved = new Map([...settings.matchAll(/^project\(":([\w-]+)"\)\.projectDir = file\("([^"]+)"\)/gm)].map(([, name, dir]) => [name, posix.join(GRADLE_ROOT, dir)]));
  return new Map([...settings.matchAll(/^include\(":([\w-]+)"\)/gm)].map(([, name]) => [name, moved.get(name) ?? `${GRADLE_ROOT}/${name}`]));
}

function sharedInto(name, script, manifest) {
  const wired = script.includes(`phoneTests.getValue("${name}")`) && /hostTests\[HostTestBuilder\.UNIT_TEST_TYPE\][\s\S]*addGeneratedSourceDirectory\(sharePhoneTests,/.test(script);
  return wired ? (manifest[name] ?? []).map((glob) => matcher(SHARED_TESTS + glob)) : [];
}

function kotlinTestsRun(repo) {
  const gradle = commandLines(repo).filter((line) => /\.\/gradlew\s/.test(line));
  const manifest = JSON.parse(repo.read(MANIFEST));
  const compiled = [];
  for (const [name, dir] of gradleModules(repo)) {
    const runs = (task) => gradle.some((line) => new RegExp(`\\s:${name}:${task}(?=\\s|$)`).test(line));
    const script = repo.read(`${dir}/build.gradle.kts`);
    if (runs("testDebugUnitTest")) {
      compiled.push(matcher(`${dir}/src/test/**`), matcher(`${dir}/src/testDebug/**`), ...sharedInto(name, script, manifest));
      if (/hostTests\[HostTestBuilder\.UNIT_TEST_TYPE\]\?\.sources\?\.java\?\.addStaticSourceDirectory\(phoneDesignTests\.path\)/.test(script)) {
        const shared = script.match(/val phoneDesignTests = projectDir\.resolve\("([^"]+)"\)/)[1];
        compiled.push(matcher(`${posix.join(dir, shared)}/**`));
      }
    }
    if (runs("connectedDebugAndroidTest")) compiled.push(matcher(`${dir}/src/androidTest/**`));
  }
  return repo.files.filter((path) => isKotlinTest(path) && compiled.some((pattern) => pattern.test(path)));
}

function swiftTestsRun(repo) {
  const packages = new Set();
  const layout = (dir) => SHARED === "mobile/shared" ? dir : dir.replace("apps/ios/", "apps/iphone/").replace("mobile/core", "packages/mobile-core").replace("mobile/shared", SHARED);
  let dir = "";
  for (const line of commandLines(repo)) {
    const moved = line.match(/^\s*cd (\S+)\s*$/);
    if (moved) dir = moved[1];
    const direct = line.match(/\bswift test\b.*--package-path (\S+)/);
    if (direct) packages.add(layout(direct[1]));
    if (/\bxcodebuild test\b/.test(line) && dir) packages.add(layout(dir));
  }
  return repo.files.filter((path) => {
    if (!isSwiftTest(path)) return false;
    const [root, target] = path.split(/\/Tests\/([^/]+)\//);
    return packages.has(root) && repo.read(`${root}/Package.swift`).includes(`"${target}"`);
  });
}

export function mobileTestsNothingRuns(repo) {
  const run = new Set([...kotlinTestsRun(repo), ...swiftTestsRun(repo)]);
  return repo.files.filter((path) => (isKotlinTest(path) || isSwiftTest(path)) && !run.has(path)).sort();
}

export function manifestProblems({ files, read }) {
  const manifest = JSON.parse(read(MANIFEST));
  const shared = files.filter((path) => path.startsWith(SHARED_TESTS)).map((path) => path.slice(SHARED_TESTS.length));
  const assigned = new Set([...(manifest.app ?? []), ...(manifest.engine ?? [])].flatMap((glob) => shared.filter((path) => matcher(glob).test(path))));
  return [
    ...[...(manifest.app ?? []), ...(manifest.engine ?? [])].filter((glob) => !shared.some((path) => matcher(glob).test(path))).map((glob) => `${glob} matches no test`),
    ...manifest.uncompiled.filter((path) => !shared.includes(path)).map((path) => `${path} is gone: take it off uncompiled`),
    ...manifest.uncompiled.filter((path) => assigned.has(path)).map((path) => `${path} runs now: take it off uncompiled`),
  ];
}

const BOUNDARY_TEST = /(?:^|\/)(?:tests?|Tests|androidTest)\/|(?:[._-]test|Tests?)\.\w+$/;

function rustTest(path, symbol, read) {
  const name = symbol?.replace(/^(?:async )?fn /, "").match(/^\w+/)?.[0];
  if (!name) return null;
  const attributes = read(path).match(new RegExp(`((?:^[ \\t]*#\\[[^\\n]*\\][ \\t]*\\n)+)[ \\t]*(?:pub(?:\\([^)]*\\))? )?(?:async )?fn ${name}\\b`, "m"))?.[1] ?? "";
  return /#\[(?:\w+::)*test\b/.test(attributes) ? attributes : null;
}

function rustTestRuns(path, attributes, { read }) {
  if (/#\[ignore\b/.test(attributes)) return false;
  const crate = path.match(/^(crates\/[^/]+|third_party\/gpui\/[^/]+)\//)?.[1];
  if (crate) return (read("Cargo.toml").match(/^members = \[([^\]]*)\]/m)?.[1] ?? "").includes(`"${crate}"`);
  return false;
}

const NODE_VALUE_FLAGS = new Set([
  "-r",
  "-C",
  "-e",
  "-p",
  "--require",
  "--import",
  "--loader",
  "--experimental-loader",
  "--conditions",
  "--eval",
  "--print",
  "--env-file",
  "--env-file-if-exists",
  "--test-concurrency",
  "--test-global-setup",
  "--test-name-pattern",
  "--test-reporter",
  "--test-reporter-destination",
  "--test-shard",
  "--test-skip-pattern",
  "--test-timeout",
  "--test-rerun-failures",
  "--test-coverage-branches",
  "--test-coverage-functions",
  "--test-coverage-lines",
  "--test-coverage-exclude",
  "--test-coverage-include",
]);

const REDIRECTION = /^(?:\d+)?(?:&>>|&>|>>|>\||>&|<>|<<<|<<-|<<|<&|>|<)/;
const ciNodeTestCache = new WeakMap();

function tokenizeShellLine(line) {
  const text = line.replace(/^\s*(?:-\s*)?run:\s*/, "");
  const tokens = [];
  let i = 0;
  let skipNextWord = false;
  const readWord = () => {
    let word = "";
    let quote = null;
    while (i < text.length) {
      const ch = text[i];
      if (quote) {
        if (ch === "\\" && quote === '"' && i + 1 < text.length) {
          word += text[i + 1];
          i += 2;
        } else if (ch === quote) {
          quote = null;
          i++;
        } else {
          word += ch;
          i++;
        }
        continue;
      }
      if (/[\s;&|()<>]/.test(ch)) break;
      if (ch === "'" || ch === '"') {
        quote = ch;
        i++;
      } else if (ch === "\\" && i + 1 < text.length) {
        word += text[i + 1];
        i += 2;
      } else if (ch === "$" && text[i + 1] === "(") {
        let depth = 1;
        word += "$(";
        i += 2;
        while (i < text.length && depth > 0) {
          if (text[i] === "(") depth++;
          else if (text[i] === ")") depth--;
          word += text[i++];
        }
      } else {
        word += ch;
        i++;
      }
    }
    return word;
  };
  while (i < text.length) {
    if (/\s/.test(text[i])) {
      i++;
      continue;
    }
    if (text[i] === "#") break;
    const redir = text.slice(i).match(REDIRECTION);
    if (redir) {
      i += redir[0].length;
      if (i < text.length && !/[\s;&|()<>#]/.test(text[i])) readWord();
      else skipNextWord = true;
      continue;
    }
    if (text[i] === "&" && text[i + 1] === "&") {
      skipNextWord = false;
      tokens.push({ op: "&&" });
      i += 2;
    } else if (text[i] === "|" && text[i + 1] === "|") {
      skipNextWord = false;
      tokens.push({ op: "||" });
      i += 2;
    } else if (/[();|&]/.test(text[i])) {
      skipNextWord = false;
      tokens.push({ op: text[i++] });
    } else {
      const word = readWord();
      if (skipNextWord) skipNextWord = false;
      else tokens.push({ word });
    }
  }
  return tokens;
}

function applyCd(words, cwd) {
  let i = 0;
  while (i < words.length && /^[A-Za-z_][A-Za-z0-9_]*=/.test(words[i])) i++;
  if (words[i] !== "cd") return undefined;
  i++;
  while (i < words.length && words[i].startsWith("-") && words[i] !== "-") {
    if (words[i++] === "--") break;
  }
  const target = words[i];
  if (!target || target === "-" || target.startsWith("/") || target.startsWith("~") || /[$`]/.test(target) || cwd === null) return null;
  const next = posix.normalize(cwd ? posix.join(cwd, target) : target).replace(/\/$/, "");
  if (next === ".") return "";
  if (next === ".." || next.startsWith("../") || next.startsWith("/")) return null;
  return next;
}

function collectNodeTestGlobs(words, cwd, globs) {
  let i = 0;
  while (i < words.length) {
    const word = words[i];
    if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(word) || word === "exec" || word === "command" || word === "time") {
      i++;
      continue;
    }
    if (word === "env") {
      i++;
      while (i < words.length) {
        const arg = words[i];
        if (arg === "-C" || arg === "--chdir" || arg.startsWith("--chdir=")) return;
        if (arg === "-u" || arg === "--unset") {
          i += 2;
          continue;
        }
        if (arg.startsWith("-") && arg !== "-") {
          i++;
          continue;
        }
        if (/^[A-Za-z_][A-Za-z0-9_]*=/.test(arg)) {
          i++;
          continue;
        }
        break;
      }
      continue;
    }
    break;
  }
  if (words[i] !== "node") return;
  let isTest = false;
  let endOfFlags = false;
  for (let j = i + 1; j < words.length; j++) {
    const word = words[j];
    if (!endOfFlags && word === "--") {
      endOfFlags = true;
      continue;
    }
    if (!endOfFlags && word.startsWith("-") && word !== "-") {
      if (word === "--test") isTest = true;
      else if (word === "-e" || word === "--eval" || word === "-p" || word === "--print") return;
      else if (NODE_VALUE_FLAGS.has(word)) j++;
      continue;
    }
    if (!isTest) return;
    if (!word || word.startsWith("/") || /[$`]/.test(word)) continue;
    if (!word.includes(".test.") && !/\.[cm]?[jt]sx?$/.test(word)) continue;
    const resolved = posix.normalize(cwd ? posix.join(cwd, word) : word).replace(/^\.\//, "");
    if (!resolved || resolved === "." || resolved === ".." || resolved.startsWith("../") || resolved.startsWith("/")) continue;
    globs.push(resolved);
  }
}

function ciNodeTestPatterns(repo) {
  if (ciNodeTestCache.has(repo)) return ciNodeTestCache.get(repo);
  const globs = [];
  for (const line of commandLines(repo)) {
    if (!/\bnode\b/.test(line) || !line.includes("--test")) continue;
    const stack = [""];
    let words = [];
    const flush = (inPipe = false) => {
      if (words.length) {
        const cwd = stack[stack.length - 1];
        const nextCwd = applyCd(words, cwd);
        if (nextCwd !== undefined) {
          if (!inPipe) stack[stack.length - 1] = nextCwd;
        } else if (cwd !== null) {
          collectNodeTestGlobs(words, cwd, globs);
        }
        words = [];
      }
    };
    for (const token of tokenizeShellLine(line)) {
      if (token.op === "(") {
        flush();
        stack.push(stack[stack.length - 1]);
      } else if (token.op === ")") {
        flush();
        if (stack.length > 1) stack.pop();
      } else if (token.op === "|") {
        flush(true);
      } else if (token.op) {
        flush();
      } else {
        words.push(token.word);
      }
    }
    flush();
  }
  const patterns = [...new Set(globs)].map(matcher);
  ciNodeTestCache.set(repo, patterns);
  return patterns;
}

function nodeTestRuns(path, repo) {
  const root = JSON.parse(repo.read("package.json")).scripts["test:root"].split(/\s+/).map((word) => word.replace(/^"|"$/g, ""));
  const globs = root.filter((word) => word.includes(".test."));
  return globs.some((glob) => matcher(glob).test(path)) ||
    ciNodeTestPatterns(repo).some((pattern) => pattern.test(path)) ||
    namedByARunner(path, repo);
}

function namedByARunner(path, repo) {
  const name = posix.basename(path);
  if (commandLines(repo).some((line) => line.includes(name))) return true;
  if (/^(?:engine\/(?:linux|desktop|ardiacore-linux|ardiacore-desktop|patches\/build)\/tests|engine\/chromium\/src\/chrome\/browser\/ardia\/tests)\/test_\w+\.py$/.test(path)) {
    return commandLines(repo).some((line) => line.includes("engine/scripts/linux-fixtures.sh"));
  }
  const core = path.match(/(?:^|\/)(import-bookmarks|import-netscape)\/test_\w+\.py$/)?.[1];
  if (core) return commandLines(repo).some((line) => line.includes("scripts/ci/core-smoke.sh")) &&
    repo.read("scripts/ci/core-smoke.sh").split("\n").some((line) => /^ARDIA_REQUIRE_IMPORT_CROSSCHECK=\S+ python3 -I /.test(line) && line.split(/\s+/).includes(path));
  const folder = path.slice(0, path.indexOf("/tests/") + 7);
  const runners = repo.files.filter((file) => file !== path && file.startsWith(folder) && /(?:\/test_\w+\.py|\.rs)$/.test(file));
  return runners.some((file) => repo.read(file).includes(name) && (file.endsWith(".rs") || namedByARunner(file, repo)));
}

export function boundaryTestsNothingRuns(rows, repo) {
  const unrun = new Set(mobileTestsNothingRuns(repo));
  const runs = (path, symbol) => {
    if (isKotlinTest(path) || isSwiftTest(path)) return !unrun.has(path);
    if (path.endsWith(".rs")) {
      const attributes = rustTest(path, symbol, repo.read);
      return attributes === null || rustTestRuns(path, attributes, repo);
    }
    if (!BOUNDARY_TEST.test(path)) return true;
    return /\.[cm]?[jt]sx?$/.test(path) ? nodeTestRuns(path, repo) : namedByARunner(path, repo);
  };
  return rows.flatMap((row) => (row.checks ?? []).filter((check) => {
    const [path, symbol] = check.split("#");
    return !runs(path, symbol);
  }).map((check) => ({ row: row.id, check })));
}
