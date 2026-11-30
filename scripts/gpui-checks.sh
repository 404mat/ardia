#!/usr/bin/env bash
# The GPUI crates checks, exactly as .github/workflows/gpui.yml runs them. Run it before pushing port changes.
#
#   scripts/gpui-checks.sh [fmt|clippy|test|schema|bundle]...   the steps to run (default: fmt clippy test schema bundle)
#
# schema checks crates/ardia-telemetry/old-app-fields.json against the old app's TypeScript (needs node and typescript).
# CARGO_TARGET_DIR is honoured; bundle writes Ardia.app to $GPUI_CHECKS_OUT (default: a temporary folder).
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac
repo="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$repo"
crates=(-p ardia-app -p ardia-state -p ardia-engine -p ardia-ui -p ardia-theme -p ardia-telemetry -p ardia-profile)
steps=("$@")
[ ${#steps[@]} -gt 0 ] || steps=(fmt clippy test schema bundle)
for step in "${steps[@]}"; do
  echo "==> $step"
  case "$step" in
    fmt) cargo fmt --check "${crates[@]}" ;;
    clippy) cargo clippy --locked --no-deps "${crates[@]}" --all-targets -- -D warnings ;;
    test)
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
      if [ "${ARDIA_REQUIRE_TRANSLATE_SHIM:-}" = 1 ]; then
        cargo test --locked --no-run --message-format=json-render-diagnostics "${crates[@]}" >"$logs/build.json"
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
        cargo test --locked --no-run "${crates[@]}"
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
          "$repo/scripts/agent/deadline" --timeout 2400 -- cargo test --locked --no-fail-fast "${crates[@]}" "${selection[@]}" >>"$logs/$name.log" 2>&1 || status=$?
        done
        echo "$status $((SECONDS - start))" >"$logs/$name.status"
      }
      run_group race-lab "--lib race_lab::" &
      lanes+=($!)
      run_group rest "--lib -- --skip race_lab::" "--bins --test *" "--doc" &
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
      ;;
    schema) node scripts/telemetry/old-app-fields.mjs --check ;;
    bundle)
      out="${GPUI_CHECKS_OUT:-$(mktemp -d "${TMPDIR:-/tmp}/gpui-checks.XXXXXX")}"
      scripts/build-gpui-macos.sh --no-framework --out "$out"
      ;;
    *) echo "gpui-checks: no step '$step' (fmt, clippy, test, schema, bundle)" >&2; exit 64 ;;
  esac
done
