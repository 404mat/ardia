#!/usr/bin/env bash
# Engine store's trusted half. For one pull request run attempt it downloads the sealed engine artifacts from this repo,
# checks the zip and meta.json under limits (unpack_artifact.py), decrypts each file and checks its size and SHA-256,
# uploads them to the private engines repo as assets of its pr-<n> prerelease, named
# <platform>-<head:12>-<run>-<attempt>-<file> (never replaced), and only then replaces the pointer asset
# latest-<platform>.json, built here from checked values, if the pull request still has that head and the pointer
# doesn't already name a newer run. It deletes the Actions artifacts afterwards. Nothing from the pull request is
# executed: its bytes are only parsed by unpack_artifact.py, decrypted by age and copied.
#
#   store-pr-engines.sh --run <id> --attempt <run>-<attempt> --pr <n> --head <sha> --engines <owner/repo> --work <dir>
#
# GH_TOKEN reads and deletes this repo's artifacts; ENGINES_TOKEN (a GitHub App installation token limited to the
# engines repo's contents) writes the release; AGE_IDENTITY decrypts.
set -euo pipefail
run="" attempt="" pr="" head="" engines="" work=""
while [ $# -gt 0 ]; do
  case "$1" in
    --run) run=$2; shift 2 ;;
    --attempt) attempt=$2; shift 2 ;;
    --pr) pr=$2; shift 2 ;;
    --head) head=$2; shift 2 ;;
    --engines) engines=$2; shift 2 ;;
    --work) work=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "store-pr-engines: unknown argument $1" >&2; exit 64 ;;
  esac
done
[[ "$run" =~ ^[0-9]+$ && "$attempt" =~ ^[0-9]+-[0-9]+$ && "${attempt%%-*}" == "$run" && "$pr" =~ ^[0-9]+$ &&
   "$head" =~ ^[0-9a-f]{40}$ && "$engines" =~ ^[A-Za-z0-9-]+/[A-Za-z0-9._-]+$ ]] ||
  { echo "store-pr-engines: bad --run, --attempt, --pr, --head or --engines" >&2; exit 64; }
here=$(cd "$(dirname "$0")" && pwd)
repo=${GITHUB_REPOSITORY:?}
max_bytes=$((1536 * 1024 * 1024))
asset_limit=$((2 * 1024 * 1024 * 1024 - 1))
: "${ENGINES_TOKEN:?}" "${AGE_IDENTITY:?}" "${GH_TOKEN:?}"
engines_gh() { GH_TOKEN=$ENGINES_TOKEN gh "$@"; }
command -v age >/dev/null || sudo apt-get install -y -qq age >/dev/null
identity=$(mktemp)
trap 'rm -f "$identity"' EXIT
printf '%s\n' "$AGE_IDENTITY" >"$identity"
rm -rf "$work" && mkdir -p "$work"
echo '[]' >"$work/stored.json"
tag="pr-$pr"

engines_gh release view "$tag" -R "$engines" >/dev/null 2>&1 ||
  engines_gh release create "$tag" -R "$engines" --prerelease --latest=false --title "Pull request #$pr" \
    --notes "Engines Engine CI built for $repo#$pr. Vouched contributors and maintainers download them with scripts/engine/fetch-ci-engine.sh."

gh api "repos/$repo/actions/runs/$run/artifacts?per_page=20" \
  --jq '.artifacts[] | select(.expired == false) | select(.name | test("^engine-(linux-x64|win-x64|mac-arm64)$")) | "\(.id) \(.name) \(.size_in_bytes)"' \
  >"$work/artifacts.txt"

while read -r id name size; do
  [ "$size" -le "$max_bytes" ] || { echo "skip $name: $size bytes" >&2; continue; }
  platform=${name#engine-}
  dest="$work/$platform"
  prefix="$platform-${head:0:12}-$attempt"
  mkdir -p "$dest/sealed" "$dest/open"
  curl -fsSL --proto =https --max-filesize "$max_bytes" -H "Authorization: Bearer $GH_TOKEN" \
    "https://api.github.com/repos/$repo/actions/artifacts/$id/zip" -o "$dest/artifact.zip"
  python3 -I "$here/unpack_artifact.py" --zip "$dest/artifact.zip" --into "$dest/sealed" --max-bytes "$max_bytes" \
    --expect-pr "$pr" --expect-head "$head" --expect-platform "$platform" >"$dest/files.tsv"
  while IFS=$'\t' read -r file sha bytes; do
    age -d -i "$identity" -o "$dest/open/$prefix-$file" "$dest/sealed/$file.age"
    [ "$(wc -c <"$dest/open/$prefix-$file" | tr -d ' ')" = "$bytes" ] || { echo "$file: size differs from meta.json" >&2; exit 1; }
    [ "$bytes" -le "$asset_limit" ] || { echo "$file: over GitHub's 2 GiB asset limit" >&2; exit 1; }
    [ "$(sha256sum "$dest/open/$prefix-$file" | awk '{ print $1 }')" = "$sha" ] || { echo "$file: SHA-256 differs from meta.json" >&2; exit 1; }
  done <"$dest/files.tsv"
  while IFS=$'\t' read -r file _ _; do
    engines_gh release upload "$tag" -R "$engines" "$dest/open/$prefix-$file"
  done <"$dest/files.tsv"
  python3 -I "$here/unpack_artifact.py" --pointer --files "$dest/files.tsv" --meta "$dest/sealed/meta.json" \
    --pr "$pr" --head "$head" --attempt "$attempt" --platform "$platform" --prefix "$prefix" >"$dest/latest-$platform.json"

  live_head=$(gh api "repos/$repo/pulls/$pr" --jq .head.sha)
  current_run=0
  if engines_gh release download "$tag" -R "$engines" -p "latest-$platform.json" -O "$dest/current.json" 2>/dev/null; then
    current_run=$(python3 -I -c 'import json,sys; print(int(json.load(open(sys.argv[1]))["attempt"].split("-")[0]))' "$dest/current.json")
  fi
  if [ "$live_head" = "$head" ] && [ "$run" -ge "$current_run" ]; then
    engines_gh release upload "$tag" -R "$engines" --clobber "$dest/latest-$platform.json"
    python3 -I -c 'import json,sys; p=sys.argv[1]; s=json.load(open(p)); s.append({"platform":sys.argv[2],"head":sys.argv[3]}); json.dump(s,open(p,"w"))' \
      "$work/stored.json" "$platform" "$head"
  else
    echo "kept the pointer: the pull request is at $live_head and the pointer names run $current_run" >&2
  fi
  gh api -X DELETE "repos/$repo/actions/artifacts/$id" >/dev/null
  rm -rf "$dest/open" "$dest/sealed" "$dest/artifact.zip"
done <"$work/artifacts.txt"
