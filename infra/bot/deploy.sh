#!/usr/bin/env bash
set -euo pipefail

here="$(cd "$(dirname "$0")" && pwd)"
app="$here/../../apps/bot"
step="${1:-all}"
. "$here/../lib.sh"

case "$step" in
  all | build | deploy) ;;
  *) echo "usage: infra/bot/deploy.sh [build|deploy]" >&2; exit 64 ;;
esac

if [ "$step" != deploy ]; then
  pnpm -C "$app" typecheck
  pnpm -C "$app" test
  rsync -a --delete --exclude node_modules --exclude dist --exclude .env --exclude .env.local "$app/" "$here/app/"
fi
if [ "$step" != build ]; then
  cd "$here"
  hexclave_deploy
fi
