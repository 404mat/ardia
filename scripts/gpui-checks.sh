#!/usr/bin/env bash
# The GPUI crates checks, exactly as .github/workflows/gpui.yml runs them. Run it before pushing port changes.
#
#   scripts/gpui-checks.sh [fmt|clippy|test|bundle]...   the steps to run (default: fmt clippy test bundle)
#
# CARGO_TARGET_DIR is honoured; bundle writes Ardia.app to $GPUI_CHECKS_OUT (default: a temporary folder).
set -euo pipefail
case "${1:-}" in -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;; esac
repo="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$repo"
crates=(-p ardia-app -p ardia-state -p ardia-engine -p ardia-ui -p ardia-theme -p ardia-telemetry -p ardia-profile -p ardia-fence)
steps=("$@")
[ ${#steps[@]} -gt 0 ] || steps=(fmt clippy test bundle)
for step in "${steps[@]}"; do
  echo "==> $step"
  case "$step" in
    fmt) cargo fmt --check "${crates[@]}" ;;
    clippy) cargo clippy --locked --no-deps "${crates[@]}" --all-targets -- -D warnings ;;
    test) cargo test --locked --no-fail-fast "${crates[@]}" ;;
    bundle)
      out="${GPUI_CHECKS_OUT:-$(mktemp -d "${TMPDIR:-/tmp}/gpui-checks.XXXXXX")}"
      scripts/build-gpui-macos.sh --no-framework --out "$out"
      ;;
    *) echo "gpui-checks: no step '$step' (fmt, clippy, test, bundle)" >&2; exit 64 ;;
  esac
done
