#!/usr/bin/env bash
# The GPUI crates checks, exactly as .github/workflows/gpui.yml runs them. Run it before pushing port changes.
#
#   scripts/gpui-checks.sh [options] [fmt|clippy|test|schema|bundle]...   the steps (default: fmt clippy test schema bundle)
#
#   --touched        test only the crates changed since origin/main (all of them when Cargo.toml, Cargo.lock or gpui changed),
#                    counting a change to a repo file a crate's code names (include_str!, a CARGO_MANIFEST_DIR join) as its own
#   --crates a,b     test only these crates (`all` for every crate, `none` for none)
#   --record         after your own `cargo clippy ... -D warnings`: run fmt and the touched crates' tests, then record
#   --inputs         print the paths the push guard treats as Rust: the Rust files and every repo file a crate reads
#   --input-crates   print each repo file outside crates/ that a crate reads, as `<crate> TAB <path>`
#   --print-touched  print the touched crates as a --crates value
#
# On a Mac outside CI the run goes through scripts/agent/run: a free cargo slot here (the check lane, or the build lane
# when bundle is a step), else the Agent check workflow on CI, whose passing run the push guard accepts. With
# GPUI_CHECKS_OUT set it stays local. GPUI_CHECKS_CI=1 sends it straight to CI (a test that fails only because of this
# Mac, such as FSEvents under load). GPUI_CHECKS_HERE=1 runs it in this shell without a slot.
#
# schema checks crates/ardia-telemetry/old-app-fields.json against the old app's TypeScript (needs node and typescript).
# CARGO_TARGET_DIR is honoured; bundle writes Ardia.app to $GPUI_CHECKS_OUT (default: a temporary folder).
# A run whose steps include fmt and clippy and all pass records, in $(git rev-parse --git-dir)/gpui-checks-ok, the Rust
# changes it checked against the merge base with origin/main and the crates it tested; scripts/agent/guard-git lets a
# Rust push through only when the pushed commit carries the same changes. Merging or rebasing on main keeps it valid.
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac
repo="$(cd "$(dirname "$0")/.." && pwd -P)"
. "$repo/scripts/lib/current-copy.sh"
refuse_old_copy "$0"
cd "$repo"
all_crates=(ardia-app ardia-state ardia-engine ardia-ui ardia-theme ardia-telemetry ardia-profile)
rust_inputs=(crates third_party/gpui Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml)

crate_reads() {
  python3 -I - "${rust_inputs[@]}" <<'PY'
import os, re, subprocess, sys

repo = os.getcwd()
skip = sys.argv[1:]
tracked = subprocess.run(["git", "ls-files", "-z"], capture_output=True, check=True).stdout.decode("utf-8", "surrogateescape").split("\0")
files = {path for path in tracked if path}
dirs = set()
for path in files:
    parts = path.split("/")
    for depth in range(1, len(parts)):
        dirs.add("/".join(parts[:depth]))
literal = re.compile(r'"((?:[^"\\\n]|\\.){1,300})"')

def tracked_path(path):
    if path in files or path in dirs:
        return path
    return None

def resolve(base, text):
    joined = os.path.normpath(os.path.join(base, text))
    relative = os.path.relpath(joined, repo)
    if relative == "." or relative.startswith(".."):
        return None
    found = tracked_path(relative)
    if found is None and ".." in text.split("/") and "/" in relative:
        found = tracked_path(os.path.dirname(relative))
    return found

def outside(path):
    if path.startswith("crates/") or path == "crates":
        return False
    return not any(path == root or path.startswith(root + "/") for root in skip)

pairs = set()
for name in sorted(os.listdir("crates")):
    crate = os.path.join(repo, "crates", name)
    if not os.path.isfile(os.path.join(crate, "Cargo.toml")):
        continue
    for path in sorted(files):
        if not (path.startswith(f"crates/{name}/") and path.endswith(".rs")):
            continue
        source = os.path.join(repo, path)
        try:
            text = open(source, encoding="utf-8", errors="replace").read()
        except OSError:
            continue
        here = os.path.dirname(source)
        for match in literal.finditer(text):
            value = match.group(1)
            if "/" not in value or any(char.isspace() for char in value) or "://" in value:
                continue
            bases = [(here, value), (crate, value.lstrip("/"))]
            if not value.startswith(("/", "../", "./")):
                bases.append((repo, value))
            for base, candidate in bases:
                found = resolve(base, candidate)
                if found is None or not outside(found):
                    continue
                if os.path.basename(found) == "Cargo.toml":
                    found = os.path.dirname(found)
                pairs.add((name, found))
for name, path in sorted(pairs):
    print(f"{name}\t{path}")
PY
}

package_flags() {
  local name
  for name in "$@"; do printf -- '-p\n%s\n' "$name"; done
}

empty_tree=4b825dc642cb6eb9a060e54bf8d69288fbee4904

change_base() {
  git merge-base origin/main HEAD 2>/dev/null || echo "$empty_tree"
}

working_tree() {
  local index path present=()
  for path in "${inputs[@]}"; do
    if [ -e "$path" ] || git ls-files --error-unmatch -- "$path" >/dev/null 2>&1; then present+=("$path"); fi
  done
  index="$(mktemp "${TMPDIR:-/tmp}/gpui-checks-index.XXXXXX")"
  cp -p "$(git rev-parse --git-path index)" "$index" 2>/dev/null || true
  GIT_INDEX_FILE="$index" git add -A -- ${present[@]+"${present[@]}"} && GIT_INDEX_FILE="$index" git write-tree
  local status=$?
  rm -f "$index"
  return $status
}

own_changes() {
  local meta path sha
  git diff --raw -z --no-renames --no-abbrev "$1" "$2" -- "${inputs[@]}" |
    while IFS= read -r -d '' meta && IFS= read -r -d '' path; do
      read -r _ _ _ sha _ <<<"$meta"
      printf 'change %s %s\n' "$sha" "$path"
    done
}

touched_crates() {
  local changes line path name names=""
  changes="$(own_changes "$(change_base)" "$(working_tree)")" || { echo all; return; }
  while IFS= read -r line; do
    [ -n "$line" ] || continue
    path="${line#change * }"
    case "$path" in
      crates/*/*) name="${path#crates/}"; names="$names${name%%/*}"$'\n' ;;
      *)
        name="$(printf '%s\n' "$reads" | awk -F '\t' -v path="$path" 'NF == 2 && (path == $2 || index(path, $2 "/") == 1) { print $1 }')"
        [ -n "$name" ] || { echo all; return; }
        names="$names$name"$'\n'
        ;;
    esac
  done <<<"$changes"
  printf '%s' "$names" | sort -u
}

checked_inputs() {
  local base tree
  base="$(change_base)"
  tree="$(working_tree)" || return 1
  echo "base $base"
  own_changes "$base" "$tree"
}

if [ -z "${GPUI_CHECKS_HERE:-}${CI:-}" ] && { [ "$(uname -s)" = Darwin ] || [ -n "${GPUI_CHECKS_CI:-}" ]; } && [ -x "$repo/scripts/agent/run" ]; then
  case " $* " in
    *" --inputs "* | *" --input-crates "* | *" --print-touched "*) ;;
    *)
      lane=(--check)
      case " $* " in
        *" bundle "* | *" --record "*) ;;
        *)
          named=0
          for arg in "$@"; do case "$arg" in fmt | clippy | test | schema) named=1 ;; esac; done
          [ "$named" = 1 ] || lane=()
          ;;
      esac
      case " $* " in *" bundle "*) lane=() ;; esac
      where=()
      [ -n "${GPUI_CHECKS_CI:-}" ] && where=(--ci)
      [ -n "${GPUI_CHECKS_OUT:-}" ] && where=(--local)
      GPUI_CHECKS_HERE=1 exec "$repo/scripts/agent/run" ${lane[@]+"${lane[@]}"} ${where[@]+"${where[@]}"} -- "$repo/scripts/gpui-checks.sh" "$@"
      ;;
  esac
fi

reads="$(crate_reads)" || { echo "gpui-checks: could not list the repo files the crates read" >&2; exit 1; }
inputs=("${rust_inputs[@]}")
while IFS= read -r line; do
  [ -n "$line" ] && inputs+=("${line#*$'\t'}")
done < <(printf '%s\n' "$reads" | sort -t $'\t' -k2,2 -u)

record=0
scope=all
while [ $# -gt 0 ]; do
  case "$1" in
    --inputs) printf '%s\n' "${inputs[@]}"; exit 0 ;;
    --input-crates) [ -z "$reads" ] || printf '%s\n' "$reads"; exit 0 ;;
    --print-touched)
      touched="$(touched_crates | paste -sd, -)"
      if [ "$touched" = all ]; then echo all; elif [ -z "$touched" ]; then echo none; else echo "$touched"; fi
      exit 0
      ;;
    --record) record=1; shift ;;
    --touched) scope=touched; shift ;;
    --crates)
      [ $# -ge 2 ] || { echo "gpui-checks: --crates needs a list" >&2; exit 64; }
      scope="$(printf '%s' "$2" | tr ',' ' ')"; shift 2 ;;
    --crates=*) scope="$(printf '%s' "${1#--crates=}" | tr ',' ' ')"; shift ;;
    -*) echo "gpui-checks: no option '$1'" >&2; exit 64 ;;
    *) break ;;
  esac
done

steps=("$@")
if [ "$record" = 1 ]; then
  [ ${#steps[@]} -eq 0 ] || { echo "gpui-checks: --record runs fmt and test itself; give it no steps" >&2; exit 64; }
  [ "$scope" != all ] || scope=touched
  steps=(fmt test)
fi
[ ${#steps[@]} -gt 0 ] || steps=(fmt clippy test schema bundle)

if [ "$scope" = touched ]; then
  scope="$(touched_crates | tr '\n' ' ')"
  scope="${scope% }"
  echo "==> touched crates: ${scope:-none}"
fi
if [ "$scope" = none ]; then scope=""; fi
if [ "$scope" = all ]; then tested=("${all_crates[@]}"); else read -r -a tested <<<"$scope" || true; fi

marker=""
before=""
if git rev-parse --git-dir >/dev/null 2>&1; then
  marker="$(git rev-parse --path-format=absolute --git-dir)/gpui-checks-ok"
fi
has_step() { [[ " ${steps[*]} " == *" $1 "* ]]; }
records=0
if [ "$record" = 1 ] || { has_step fmt && has_step clippy; }; then records=1; fi
if [ -n "$marker" ] && { has_step fmt || has_step clippy || has_step test; }; then rm -f "$marker"; fi
if [ -n "$marker" ] && [ "$records" = 1 ]; then
  before="$(checked_inputs)" || { echo "gpui-checks: could not read the Rust changes to record" >&2; exit 1; }
fi

for step in "${steps[@]}"; do
  echo "==> $step"
  case "$step" in
    fmt) cargo fmt --check $(package_flags "${all_crates[@]}") ;;
    clippy) cargo clippy --locked --no-deps $(package_flags "${all_crates[@]}") --all-targets -- -D warnings ;;
    test)
      if [ ${#tested[@]} -eq 0 ]; then
        echo "no touched crates to test"
      else
        read -r -a flags <<<"$(package_flags "${tested[@]}" | tr '\n' ' ')"
        logs="$(mktemp -d "${TMPDIR:-/tmp}/gpui-tests.XXXXXX")"
        lanes=()
        stop_lanes() {
          local lane children child
          for lane in ${lanes[@]+"${lanes[@]}"}; do
            children=$(pgrep -P "$lane" 2>/dev/null || true)
            kill -TERM "$lane" 2>/dev/null || true
            for child in $children; do kill -TERM "$child" 2>/dev/null || true; done
          done
          wait 2>/dev/null || true
          rm -rf "$logs"
        }
        trap stop_lanes EXIT
        trap 'exit 130' INT
        trap 'exit 143' TERM
        if [ "${ARDIA_REQUIRE_TRANSLATE_SHIM:-}" = 1 ] && [[ " ${tested[*]} " == *" ardia-app "* ]]; then
          cargo test --locked --no-run --message-format=json-render-diagnostics "${flags[@]}" >"$logs/build.json"
          python3 -I - "$logs/build.json" <<'PY'
import json, sys
scripts = []
for line in open(sys.argv[1]):
    try:
        message = json.loads(line)
    except ValueError:
        continue
    package = message.get("package_id", "").replace("\\", "/")
    if message.get("reason") == "build-script-executed" and ("/ardia-app#" in package or "#ardia-app@" in package):
        scripts.append(message)
if not scripts:
    sys.exit("gpui-checks: cargo reported no build script for ardia-app, so the translation shim can't be checked")
if not all("translate_shim" in message.get("cfgs", []) for message in scripts):
    sys.exit("gpui-checks: ardia-app built without the translation shim (swiftc failed in crates/ardia-app/build.rs), so page translation would be off")
print("==> the translation shim is built and linked")
PY
        else
          cargo test --locked --no-run "${flags[@]}"
        fi
        groups=(race-lab rest)
        run_group() {
          local name=$1
          shift
          local start=$SECONDS
          local status=0
          local selection
          for selection in "$@"; do
            read -ra selection <<<"$selection"
            "$repo/scripts/agent/deadline" --timeout 2400 -- cargo test --locked --no-fail-fast "${flags[@]}" "${selection[@]}" >>"$logs/$name.log" 2>&1 || status=$?
          done
          echo "$status $((SECONDS - start))" >"$logs/$name.status"
        }
        run_group race-lab "--lib race_lab::" &
        lanes+=($!)
        targets="--bins"
        if cargo metadata --locked --no-deps --format-version 1 | python3 -I -c 'import json, sys; tested = set(sys.argv[1:]); sys.exit(0 if any("test" in target["kind"] for package in json.load(sys.stdin)["packages"] if package["name"] in tested for target in package["targets"]) else 1)' "${tested[@]}"; then
          targets="--bins --test *"
        fi
        run_group rest "--lib -- --skip race_lab::" "$targets" "--doc" &
        lanes+=($!)
        wait ${lanes[@]+"${lanes[@]}"}
        lanes=()
        failed=0
        for name in "${groups[@]}"; do
          read -r status seconds <"$logs/$name.status"
          echo "==> test group $name: exit $status in ${seconds}s"
          [ -z "${GITHUB_ACTIONS:-}" ] || echo "::group::test group $name"
          cat "$logs/$name.log"
          [ -z "${GITHUB_ACTIONS:-}" ] || echo "::endgroup::"
          [ "$status" = 0 ] || failed=1
        done
        for name in "${groups[@]}"; do
          read -r status seconds <"$logs/$name.status"
          [ "$status" = 0 ] || { echo "test group $name failed with exit $status:" >&2; grep -E '^(test .* FAILED|failures:|    [a-z_:]+$|error)' "$logs/$name.log" >&2 || true; }
        done
        stop_lanes
        trap - EXIT INT TERM
        [ "$failed" = 0 ]
      fi
      ;;
    schema) node scripts/telemetry/old-app-fields.mjs --check ;;
    bundle)
      out="${GPUI_CHECKS_OUT:-$(mktemp -d "${TMPDIR:-/tmp}/gpui-checks.XXXXXX")}"
      scripts/build-gpui-macos.sh --no-framework --out "$out"
      ;;
    *) echo "gpui-checks: no step '$step' (fmt, clippy, test, schema, bundle)" >&2; exit 64 ;;
  esac
done

if [ -n "$before" ]; then
  after="$(checked_inputs)" || after=""
  if [ "$after" = "$before" ]; then
    tested_line=""
    if has_step test; then
      if [ "$scope" = all ]; then tested_line=all; else tested_line="${tested[*]-}"; fi
    fi
    {
      echo "head $(git rev-parse HEAD 2>/dev/null || echo none)"
      echo "steps ${steps[*]}"
      echo "tested $tested_line"
      echo "$before"
    } >"$marker"
    echo "==> recorded the checked Rust changes for the push guard (tested: ${tested_line:-none})"
  else
    echo "gpui-checks: Rust files changed while the checks ran; nothing recorded, run it again before pushing" >&2
    exit 1
  fi
fi
