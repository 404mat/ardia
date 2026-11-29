infra_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
HEXCLAVE_PROJECT_ID="49be2e2e-87c4-433e-b42f-f255854bff56"

hexclave_deploy() {
  local cli
  local pinned="$infra_dir/hexclave-cli/node_modules/.bin/hexclave"
  if [ -n "${HEXCLAVE:-}" ]; then
    read -r -a cli <<<"$HEXCLAVE"
  else
    if [ ! -x "$pinned" ]; then
      echo "==> Installing the pinned Hexclave CLI from infra/hexclave-cli/package-lock.json" >&2
      npm ci --prefix "$infra_dir/hexclave-cli" --ignore-scripts --no-audit --no-fund >&2 \
        || { echo "error: couldn't install the Hexclave CLI from infra/hexclave-cli/package-lock.json" >&2; return 1; }
      [ -x "$pinned" ] || { echo "error: npm ci left no $pinned" >&2; return 1; }
    fi
    cli=("$pinned")
  fi
  "${cli[@]}" deploy --cloud-project-id "$HEXCLAVE_PROJECT_ID" "$@"
}
