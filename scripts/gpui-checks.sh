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
      cargo test --locked --no-run "${crates[@]}"
      logs="$(mktemp -d "${TMPDIR:-/tmp}/gpui-tests.XXXXXX")"
      lanes=()
      stop_tree() {
        local child
        for child in $(pgrep -P "$1" 2>/dev/null); do stop_tree "$child"; done
        kill "$1" 2>/dev/null || true
      }
      stop_lanes() {
        local pid
        for pid in ${lanes[@]+"${lanes[@]}"}; do stop_tree "$pid"; done
        wait 2>/dev/null || true
        rm -rf "$logs"
      }
      trap stop_lanes EXIT
      trap 'exit 130' INT
      trap 'exit 143' TERM
      groups=(race-lab rest)
      run_group() {
        local name=$1
        shift
        local start=$SECONDS
        local status=0
        local selection
        for selection in "$@"; do
          read -ra selection <<<"$selection"
          cargo test --locked --no-fail-fast "${crates[@]}" "${selection[@]}" >>"$logs/$name.log" 2>&1 || status=$?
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
