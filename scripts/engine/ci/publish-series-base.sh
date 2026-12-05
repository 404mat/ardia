#!/usr/bin/env bash
# Publishes the one series base archive series-base-pack.py pack left in <dir>, and prints the series-bases.tsv row
# it wrote as row=<row> (for $GITHUB_OUTPUT); every other line goes to stderr.
#
#   publish-series-base.sh --dir <dir>
#
# <dir> must hold exactly one series-base-*.tar.xz, its manifest, and its .sha256 as the one line
# `<SHA-256>  <the archive's own name>`. series-base-pack.py publish uploads them and writes the row; a publish that
# writes no row for this archive fails.
set -euo pipefail
dir=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dir) dir=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "publish-series-base: unknown argument $1" >&2; exit 64 ;;
  esac
done
die() { echo "publish-series-base: $*" >&2; exit 1; }
[ -d "$dir" ] || die "--dir is required and must exist"
: "${GH_TOKEN:?}"
repo=$(cd "$(dirname "$0")/../../.." && pwd)
table=$repo/scripts/engine/series-bases.tsv
shopt -s nullglob
archives=("$dir"/series-base-*.tar.xz)
[ "${#archives[@]}" = 1 ] || die "$dir holds ${#archives[@]} series base archives, not one"
archive=${archives[0]}
name=$(basename "$archive")
[ -s "$archive.manifest.json" ] || die "no $name.manifest.json beside the archive"
expected="$(shasum -a 256 "$archive" | awk '{ print $1 }')  $name"
[ -f "$archive.sha256" ] && [ "$(wc -l <"$archive.sha256" | tr -d ' ')" = 1 ] && [ "$(cat "$archive.sha256")" = "$expected" ] ||
  die "$name.sha256 isn't the one line '$expected'"
python3 "$repo/scripts/engine/series-base-pack.py" publish "$archive" --repo "${GITHUB_REPOSITORY:-ardia-browser/ardia}" >&2
rows=$(awk -F '\t' -v n="$name" '$8 == n' "$table")
[ "$(printf '%s\n' "$rows" | grep -c .)" = 1 ] || die "series-bases.tsv has no single row for $name after the publish"
printf 'row=%s\n' "$rows"
