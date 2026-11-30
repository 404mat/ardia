#!/usr/bin/env bash
set -euo pipefail

usage="usage: apt-install.sh <package>...
  Installs Ubuntu packages without their Recommends. With ARDIA_APT_CACHE (the linux-setup action's cache folder), it
  first puts back the package lists and .debs a run saved there, installs from them without touching the mirror, and
  runs apt-get update only when that isn't enough; afterwards it keeps the lists and every .deb in the folder for the
  cache to save. Prints how many MB apt fetched and how long each apt command took."
[ "$#" -gt 0 ] || { echo "$usage" >&2; exit 2; }
cache="${ARDIA_APT_CACHE:-}"
log="$(mktemp "${RUNNER_TEMP:-/tmp}/apt-install.XXXXXX")"
trap 'rm -f "$log"' EXIT
archives=/var/cache/apt/archives
lists=/var/lib/apt/lists
apt_options=(-o Acquire::Retries=3 -o Acquire::http::Timeout=30 -o APT::Keep-Downloaded-Packages=true)

apt_get() {
  local started=$SECONDS status=0
  { sudo DEBIAN_FRONTEND=noninteractive apt-get "${apt_options[@]}" -q "$@"; } >"$log" 2>&1 || status=$?
  grep -E '^(Need to get|Fetched|E:|Err:|W: Failed)' "$log" | sed 's/^/    /' || true
  echo "  apt-get $1: $((SECONDS - started)) s (exit $status)"
  [ "$status" = 0 ] || tail -20 "$log" | sed 's/^/    /'
  return "$status"
}
update() { apt_get update --allow-releaseinfo-change; }
install() { apt_get install -y --no-install-recommends "$@"; }

cached_lists=0
if [ -n "$cache" ] && [ -d "$cache/lists" ] && [ -n "$(ls -A "$cache/lists" 2>/dev/null)" ]; then
  sudo cp "$cache/lists/"* "$lists/"
  cached_lists=1
fi
if [ -n "$cache" ] && [ -d "$cache/debs" ]; then
  find "$cache/debs" -maxdepth 1 -name '*.deb' -print0 | sudo xargs -0 -r cp -n -t "$archives/"
fi
echo "apt: $(find "$archives" -maxdepth 1 -name '*.deb' | wc -l | tr -d ' ') .debs on hand, package lists $([ "$cached_lists" = 1 ] && echo "from the cache" || echo "from the mirror")"

if [ "$cached_lists" = 1 ] && install "$@"; then
  :
else
  [ "$cached_lists" = 0 ] || echo "  the cached package lists weren't enough: updating them from the mirror"
  update
  install "$@"
fi

if [ -n "$cache" ]; then
  sudo apt-get -qq autoclean
  rm -rf "$cache/debs" "$cache/lists"
  mkdir -p "$cache/debs" "$cache/lists"
  find "$archives" -maxdepth 1 -name '*.deb' -print0 | xargs -0 -r cp -n -t "$cache/debs/"
  sudo find "$lists" -maxdepth 1 -type f ! -name lock -exec cp -t "$cache/lists/" {} +
  sudo chown -R "$(id -u):$(id -g)" "$cache"
  echo "apt: kept $(du -sm "$cache" | cut -f1) MB of package lists and .debs for the cache"
fi
