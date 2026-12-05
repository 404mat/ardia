#!/usr/bin/env bash
# Publishes an engine Engine CI built on a release/ branch, from the archives tree.sh package left in <dest>, and
# prints its table row as row-<platform>=<row> (for $GITHUB_OUTPUT); every other line goes to stderr.
#
#   publish-release-branch.sh --platform mac-arm64|linux-x64 --dest <dir> [--framework <Chromium Framework.framework>]
#   publish-release-branch.sh --platform mac-arm64|linux-x64 --dest <dir> --check-only
#
# --check-only checks <dest> against this checkout and stops: its engine-key is the checkout's key, it holds exactly
# engine-key and the platform's assets, and each .sha256 is byte for byte the line `<SHA-256>  <the file's own name>`
# for its file. Run it before unpacking an archive from <dest>; a full run checks the same again.
# The engine-<key:12> prerelease is created at this commit when it doesn't exist yet. Its assets are uploaded without
# --clobber: an asset already there must be the same bytes, or the publish stops for a maintainer to look at. Before
# the upload every .sha256 must name its file, and a Mac framework's UUIDs (--framework, the packed one will do: strip
# keeps them) must be in its -uuids.txt; after it, every asset's digest is checked against the local file and the
# release's dSYMs must name the framework (scripts/lib/engine-symbols-published.sh). A key its table already pins
# publishes nothing.
set -euo pipefail
platform="" dest="" framework="" check_only=0
while [ $# -gt 0 ]; do
  case "$1" in
    --platform) platform=$2; shift 2 ;;
    --dest) dest=$2; shift 2 ;;
    --framework) framework=$2; shift 2 ;;
    --check-only) check_only=1; shift ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "publish-release-branch: unknown argument $1" >&2; exit 64 ;;
  esac
done
repo=$(cd "$(dirname "$0")/../../.." && pwd)
: "${dest:?--dest is required}"
[ "$check_only" = 1 ] || : "${GH_TOKEN:?}"
die() { echo "publish-release-branch: $*" >&2; exit 1; }
[[ "${GITHUB_REF:-}" == refs/heads/release/* ]] || die "only a release/ branch publishes this way (GITHUB_REF is ${GITHUB_REF:-unset})"
gh_repo=${GITHUB_REPOSITORY:-ardia-browser/ardia}
commit=$(git -C "$repo" rev-parse HEAD)
[ -z "$(git -C "$repo" status --porcelain --untracked-files=no)" ] || die "the checkout has uncommitted changes"

case "$platform" in
  mac-arm64)
    key=$("$repo/engine/engine-key.sh" --platform macos)
    k=${key:0:12} table=$repo/packages/ardiacore/prebuilt-engines.tsv
    asset=ArdiaCore-$k.tar.xz
    names=("$asset" "$asset.sha256" "ArdiaCore-$k-symbols.tar.xz" "ArdiaCore-$k-uuids.txt" "ArdiaCore-$k-source.tar.xz")
    [ -n "$framework" ] || [ "$check_only" = 1 ] || die "a Mac engine needs --framework for its symbols check" ;;
  linux-x64)
    key=$("$repo/engine/engine-key.sh" --platform linux)
    k=${key:0:12} table=$repo/packages/ardiacore/prebuilt-engines-linux.tsv
    asset=ArdiaCore-$k-linux-x64.tar.xz
    names=("$asset" "$asset.sha256" "ArdiaCore-$k-linux-x64-symbols.tar.xz" "ArdiaCore-$k-linux-x64-symbols.tar.xz.sha256") ;;
  *) die "unknown platform ${platform:-none}" ;;
esac
tag=engine-$k
[ -f "$dest/engine-key" ] && [ "$(cat "$dest/engine-key")" = "$key" ] || die "$dest/engine-key isn't this checkout's $platform key $key"
if [ "$check_only" = 0 ] && awk -v k="$key" '$1 == k { found = 1 } END { exit !found }' "$table"; then
  echo "publish-release-branch: $(basename "$table") already pins $key; nothing to publish" >&2
  exit 0
fi
for name in "${names[@]}"; do
  [ -f "$dest/$name" ] && [ -s "$dest/$name" ] || die "tree.sh package left no $name in $dest as a non-empty file"
done
listed=$(cd "$dest" && find . -mindepth 1 -maxdepth 1 | sed 's|^\./||' | LC_ALL=C sort)
wanted=$(printf '%s\n' engine-key "${names[@]}" | LC_ALL=C sort)
[ "$listed" = "$wanted" ] || die "$dest holds other files than engine-key and $platform's assets: $(comm -23 <(printf '%s\n' "$listed") <(printf '%s\n' "$wanted") | tr '\n' ' ')"
sha=$(shasum -a 256 "$dest/$asset" | awk '{ print $1 }')
for name in "${names[@]}"; do
  case "$name" in
    *.sha256)
      target=${name%.sha256}
      expected="$(shasum -a 256 "$dest/$target" | awk '{ print $1 }')  $target"
      cmp -s "$dest/$name" <(printf '%s\n' "$expected") ||
        die "$name isn't the one line '$expected'" ;;
  esac
done
if [ "$check_only" = 1 ]; then
  echo "publish-release-branch: $dest holds $platform's $key engine with matching checksums" >&2
  exit 0
fi
if [ "$platform" = mac-arm64 ]; then
  binary="$framework/Versions/Current/Chromium Framework"
  [ -f "$binary" ] || die "no Chromium Framework at $framework"
  uuids=$(dwarfdump --uuid "$binary" | awk '/^UUID: / { gsub(/[()]/, "", $3); print tolower($2) "\t" $3 }')
  [ -n "$uuids" ] || die "dwarfdump found no UUID in $binary"
  while IFS=$'\t' read -r uuid arch; do
    awk -F '\t' -v u="$uuid" -v a="$arch" '$1 == u && $2 == a { found = 1 } END { exit !found }' "$dest/ArdiaCore-$k-uuids.txt" ||
      die "ArdiaCore-$k-uuids.txt doesn't list the framework's $uuid ($arch): the symbols are from another build"
  done <<<"$uuids"
fi

digests() {
  gh api "repos/$gh_repo/releases/tags/$tag" --jq '.assets[] | select(.state == "uploaded") | [.name, (.digest // "")] | @tsv'
}
if gh release view "$tag" -R "$gh_repo" >/dev/null 2>&1; then
  [ "$(gh release view "$tag" -R "$gh_repo" --json isPrerelease,isDraft --jq '.isPrerelease and (.isDraft | not)')" = true ] ||
    die "$tag exists and isn't a published prerelease"
else
  gh release create "$tag" -R "$gh_repo" --prerelease --latest=false --target "$commit" --title "Engine $k" \
    --notes "ArdiaCore's $platform engine for engine key $key, built by Engine CI on ${GITHUB_REF#refs/heads/} at $commit. Not an app release." >&2
fi
present=$(digests)
pending=()
for name in "${names[@]}"; do
  local_digest="sha256:$(shasum -a 256 "$dest/$name" | awk '{ print $1 }')"
  remote_digest=$(awk -F '\t' -v n="$name" '$1 == n { print $2; exit }' <<<"$present")
  if [ -z "$remote_digest" ]; then
    pending+=("$dest/$name")
  elif [ "$remote_digest" != "$local_digest" ]; then
    die "$tag already holds a different $name ($remote_digest, this build's is $local_digest); check it by hand"
  fi
done
[ "${#pending[@]}" = 0 ] || gh release upload "$tag" -R "$gh_repo" "${pending[@]}" >&2
present=$(digests)
for name in "${names[@]}"; do
  [ "$(awk -F '\t' -v n="$name" '$1 == n { print $2; exit }' <<<"$present")" = "sha256:$(shasum -a 256 "$dest/$name" | awk '{ print $1 }')" ] ||
    die "$tag's $name isn't the bytes this run built after the upload"
done
if [ "$platform" = mac-arm64 ]; then
  "$repo/scripts/lib/engine-symbols-published.sh" "$tag" "$framework" >&2 || die "$tag's symbols don't name this engine's crashes"
fi
echo "publish-release-branch: published $tag at $commit" >&2
echo "row-$platform=$(printf '%s\t%s\t%s' "$key" "$tag" "$sha")"
