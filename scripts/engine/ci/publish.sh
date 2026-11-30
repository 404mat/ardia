#!/usr/bin/env bash
# Publishes the engine a main build packed, with the publishers the builders use, and prints the table row for
# commit-tables.sh as row-<platform>=<row> (for $GITHUB_OUTPUT). Runs only in the engine-publish environment, from main.
#
#   publish.sh --platform mac-arm64|linux-x64|win-x64 --root <tree root> --dest <dir>
#
#   mac-arm64  scripts/publish-engine.sh: the engine-<key:12> prerelease, its symbols and source, and the
#              prebuilt-engines.tsv row
#   linux-x64  scripts/linux/publish-engine.sh --upload: the same prerelease's Linux assets and the
#              prebuilt-engines-linux.tsv row
#   win-x64    the windows-engine-x64-<key:12> prerelease with ardia-chromium-win-x64.zip and its SHA-256. prebuilt.json
#              pins x64 and arm64 together and arm64 isn't built in CI yet, so its row only names the release for the
#              tables pull request to mention
#
# A key whose row is already in its table publishes nothing and prints no row. A key whose release already holds its
# archive uploads nothing and prints the row from that asset's digest, so a rerun never replaces an asset a pending
# table row names. Only the row goes to stdout; every publisher's own output goes to stderr.
set -euo pipefail
platform="" root="" dest=""
while [ $# -gt 0 ]; do
  case "$1" in
    --platform) platform=$2; shift 2 ;;
    --root) root=$2; shift 2 ;;
    --dest) dest=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "publish: unknown argument $1" >&2; exit 64 ;;
  esac
done
repo=$(cd "$(dirname "$0")/../../.." && pwd)
: "${GH_TOKEN:?}" "${root:?}" "${dest:?}"
[ "${GITHUB_REF:-}" = refs/heads/main ] || { echo "publish: only main publishes" >&2; exit 1; }
git -C "$repo" fetch -q origin main
git -C "$repo" merge-base --is-ancestor HEAD origin/main || { echo "publish: HEAD isn't on origin/main" >&2; exit 1; }
export AC_CHROMIUM_BUILD=$root CHROMIUM_SRC=$root/chromium_git/chromium/src AC_LOCK_ROOT=$root/.locks
mkdir -p "$dest" "$AC_LOCK_ROOT"
gh_repo=${GITHUB_REPOSITORY:-ardia-browser/ardia}

release_json() {
  local tag=$1 attempt out
  for attempt in 1 2 3; do
    if out=$(gh api "repos/$gh_repo/releases/tags/$tag" 2>"$dest/gh-release.err"); then
      printf '%s' "$out"
      return 0
    fi
    grep -q 'HTTP 404' "$dest/gh-release.err" && return 1
    sleep $((attempt * 10))
  done
  echo "publish: can't read the release $tag: $(tail -1 "$dest/gh-release.err")" >&2
  return 2
}

published_row() {
  local key=$1 tag=$2 asset=$3 release digest name missing=()
  shift 3
  release=$(release_json "$tag") || { [ $? = 1 ] && return 1; exit 1; }
  [ "$(jq -r .prerelease <<<"$release")" = true ] || { echo "publish: $tag exists and isn't a prerelease" >&2; exit 1; }
  jq -e --arg name "$asset" 'any(.assets[]; .name == $name)' <<<"$release" >/dev/null || return 1
  digest=$(jq -r --arg name "$asset" '.assets[] | select(.name == $name) | .digest // ""' <<<"$release")
  [[ "$digest" =~ ^sha256:[0-9a-f]{64}$ ]] || { echo "publish: $tag holds $asset without a SHA-256 digest; check it by hand" >&2; exit 1; }
  for name in "$@"; do
    jq -e --arg name "$name" 'any(.assets[]; .name == $name and .size > 0)' <<<"$release" >/dev/null || missing+=("$name")
  done
  if [ "${#missing[@]}" -gt 0 ]; then
    echo "publish: $tag holds $asset but not ${missing[*]}: upload those by hand without replacing $asset, then rerun" >&2
    exit 1
  fi
  if [ "$platform" = mac-arm64 ]; then
    "$repo/scripts/lib/engine-symbols-published.sh" "$tag" "$CHROMIUM_SRC/out/Release_GN_arm64/Chromium Framework.framework" >&2 ||
      { echo "publish: $tag's symbols don't name this engine's crashes; fix them by hand before its row goes in" >&2; exit 1; }
  fi
  echo "publish: $tag already holds $asset and its companions; keeping them" >&2
  echo "row-$platform=$(printf '%s\t%s\t%s' "$key" "$tag" "${digest#sha256:}")"
  exit 0
}

case "$platform" in
  mac-arm64)
    table=$repo/packages/ardiacore/prebuilt-engines.tsv
    key=$("$repo/engine/engine-key.sh" --platform macos)
    awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$table" && exit 0
    k=${key:0:12}
    published_row "$key" "engine-$k" "ArdiaCore-$k.tar.xz" "ArdiaCore-$k.tar.xz.sha256" "ArdiaCore-$k-symbols.tar.xz" \
      "ArdiaCore-$k-uuids.txt" "ArdiaCore-$k-source.tar.xz" || true
    before=$(wc -l <"$table")
    "$repo/scripts/publish-engine.sh" --out "$dest/publish" "$CHROMIUM_SRC/out/Release_GN_arm64/Chromium Framework.framework" >&2
    row=$(tail -n +"$((before + 1))" "$table" | head -1)
    git -C "$repo" checkout -- "$table"
    ;;
  linux-x64)
    table=$repo/packages/ardiacore/prebuilt-engines-linux.tsv
    key=$("$repo/engine/engine-key.sh" --platform linux)
    awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$table" && exit 0
    k=${key:0:12}
    published_row "$key" "engine-$k" "ArdiaCore-$k-linux-x64.tar.xz" "ArdiaCore-$k-linux-x64.tar.xz.sha256" \
      "ArdiaCore-$k-linux-x64-symbols.tar.xz" "ArdiaCore-$k-linux-x64-symbols.tar.xz.sha256" || true
    "$repo/scripts/linux/publish-engine.sh" --out "$CHROMIUM_SRC/out/Release_GN_linux_x64" --source "$repo" \
      --dest "$dest/publish" --repo "$gh_repo" --upload >"$dest/publish.log"
    row=$(tail -1 "$dest/publish.log")
    git -C "$repo" checkout -- "$table"
    ;;
  win-x64)
    key=$("$repo/engine/engine-key.sh" --platform win)
    [ "$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["key"])' "$repo/scripts/windows/engine/prebuilt.json")" != "$key" ] || exit 0
    zip=$dest/ardia-chromium-win-x64.zip
    [ -f "$zip" ] || { echo "publish: no $zip (tree.sh package first)" >&2; exit 1; }
    tag="windows-engine-x64-${key:0:12}"
    published_row "$key" "$tag" "$(basename "$zip")" "$(basename "$zip").sha256" || true
    sha=$(sha256sum "$zip" | awk '{ print $1 }')
    echo "$sha  $(basename "$zip")" >"$zip.sha256"
    gh release view "$tag" -R "$gh_repo" >/dev/null 2>&1 ||
      gh release create "$tag" -R "$gh_repo" --prerelease --latest=false --target "$(git -C "$repo" rev-parse HEAD)" \
        --title "Windows x64 engine ${key:0:12}" \
        --notes "Windows x64 engine for engine key $key (engine/engine-key.sh --platform win), built by Engine CI. prebuilt.json still needs the arm64 engine of the same key. Not an app release." >&2
    gh release upload "$tag" -R "$gh_repo" "$zip" "$zip.sha256" >&2
    row=$(printf '%s\t%s\t%s' "$key" "$tag" "$sha")
    ;;
  *) echo "publish: unknown platform $platform" >&2; exit 64 ;;
esac
[[ "$row" =~ ^[0-9a-f]{40}$'\t' ]] || { echo "publish: the publisher printed no table row" >&2; exit 1; }
echo "row-$platform=$row"
