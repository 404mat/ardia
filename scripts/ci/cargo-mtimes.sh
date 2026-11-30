#!/usr/bin/env bash
# Lets a restored cargo target dir stay fresh in a new checkout. Cargo judges path crates by their sources' mtimes,
# and a fresh checkout gives every file the current time, so without this every workspace crate rebuilds.
#
#   scripts/ci/cargo-mtimes.sh <target dir> [pathspec...]
#
# Run it after the cache restore and before cargo. A tracked file whose content and path match <target dir>/.source-mtimes
# gets back the mtime it had in the run that saved that cache; every other file gets the current second, so cargo rebuilds
# what changed. Each folder gets the newest mtime of the files under it, or the current second when a file under it is new,
# changed or gone, since build scripts can watch a folder with rerun-if-changed. It then writes the manifest for this
# checkout, which the next run reads from the saved cache.
set -euo pipefail
case "${1:-}" in -h | --help | "") awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; [ -n "${1:-}" ]; exit $? ;; esac
target=$1
shift
manifest="$target/.source-mtimes"
export TZ=UTC
now=$(date +%Y%m%d%H%M.%S)
work=$(mktemp -d "${TMPDIR:-/tmp}/cargo-mtimes.XXXXXX")
trap 'rm -rf "$work"' EXIT
mkdir -p "$target"
[ -f "$manifest" ] || : >"$manifest"

git -c core.quotePath=false ls-files -s -- "$@" |
  awk -F '\t' '{ split($1, f, " "); if (f[1] != "120000" && f[1] != "160000") print f[2] "\t" $2 }' >"$work/current"

awk -F '\t' -v now="$now" -v out="$work/manifest" -v lists="$work/list." -v dirs="$work/dirs." '
  function newest(path, stamp, parent) {
    while ((parent = path) ~ /\//) {
      sub(/\/[^\/]*$/, "", parent)
      if (!(parent in dir) || dir[parent] < stamp) dir[parent] = stamp
      path = parent
    }
  }
  FILENAME == ARGV[1] { cached[$2 "\t" $3] = $1; cachedPath[$3] = 1; next }
  {
    key = $1 "\t" $2
    stamp = (key in cached) ? cached[key] : now
    if (key in cached) kept++; else fresh++
    print stamp "\t" key > out
    printf "%s%c", $2, 0 > (lists stamp)
    present[$2] = 1
    newest($2, stamp)
  }
  END {
    for (path in cachedPath) if (!(path in present)) { gone++; newest(path, now) }
    for (path in dir) printf "%s%c", path, 0 > (dirs dir[path])
    printf "%d files keep their cached mtime, %d are new or changed, %d are gone\n", kept, fresh, gone
    printf "" > out
  }
' "$manifest" "$work/current"

for list in "$work"/list.* "$work"/dirs.*; do
  [ -e "$list" ] || continue
  stamp=${list##*/}
  xargs -0 touch -c -t "${stamp#*.}" <"$list"
done
mv "$work/manifest" "$manifest"
