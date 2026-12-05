#!/usr/bin/env bash
# Publishes the one series base archive series-base-pack.py pack left in <dir>, and prints the series-bases.tsv row
# it wrote as row=<row> (for $GITHUB_OUTPUT); every other line goes to stderr.
#
#   publish-series-base.sh --dir <dir> --platform mac|linux --cpu arm64|x64
#
# <dir> must hold exactly one series-base-*.tar.xz, its manifest, and its .sha256, byte for byte the line
# `<SHA-256>  <the archive's own name>`. series-base-pack.py publish uploads them and writes the row; a publish that
# writes no row for this archive fails, and so does a row whose nine fields aren't the platform, the CPU, env.sh's
# Chromium, helium-pins.ini's helium-chromium and platform commits, a 64-hex inputs digest, the tag
# series-base-<chromium>-<helium-chromium:12>, the archive's name and the SHA-256 GitHub gives for that asset on the
# release (series-base-pack.py keeps an archive already published under the name with the same files, whose bytes can
# differ from this one's by its packed_at). The row is split on every tab, so an empty field counts as one.
set -euo pipefail
dir="" platform="" cpu=""
while [ $# -gt 0 ]; do
  case "$1" in
    --dir) dir=$2; shift 2 ;;
    --platform) platform=$2; shift 2 ;;
    --cpu) cpu=$2; shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "publish-series-base: unknown argument $1" >&2; exit 64 ;;
  esac
done
die() { echo "publish-series-base: $*" >&2; exit 1; }
[ -d "$dir" ] || die "--dir is required and must exist"
case "$platform:$cpu" in mac:arm64) section="helium-macos" ;; linux:x64) section="helium-linux" ;; *) die "--platform mac --cpu arm64 or --platform linux --cpu x64" ;; esac
: "${GH_TOKEN:?}"
repo=$(cd "$(dirname "$0")/../../.." && pwd)
table=$repo/scripts/engine/series-bases.tsv
shopt -s nullglob
archives=("$dir"/series-base-*.tar.xz)
[ "${#archives[@]}" = 1 ] || die "$dir holds ${#archives[@]} series base archives, not one"
archive=${archives[0]}
name=$(basename "$archive")
[ -f "$archive" ] && [ -s "$archive" ] || die "$name isn't a non-empty file"
[ -f "$archive.manifest.json" ] && [ -s "$archive.manifest.json" ] || die "no $name.manifest.json beside the archive"
expected="$(shasum -a 256 "$archive" | awk '{ print $1 }')  $name"
[ -f "$archive.sha256" ] && cmp -s "$archive.sha256" <(printf '%s\n' "$expected") ||
  die "$name.sha256 isn't the one line '$expected'"
python3 "$repo/scripts/engine/series-base-pack.py" publish "$archive" --repo "${GITHUB_REPOSITORY:-ardia-browser/ardia}" >&2
rows=$(awk -F '\t' -v n="$name" '$8 == n' "$table")
[ "$(printf '%s\n' "$rows" | grep -c .)" = 1 ] || die "series-bases.tsv has no single row for $name after the publish"
pin() { awk -F ' *= *' -v s="[$1]" -v k=commit '/^\[/ { c = $0 } c == s && $1 == k { print $2 }' "$repo/engine/patches/build/helium-pins.ini"; }
chromium=$(sed -n 's/^export CHROMIUM_VERSION=//p' "$repo/engine/patches/build/env.sh")
helium=$(pin helium-chromium)
helium_platform=$(pin "$section")
fields=()
while IFS= read -r field; do fields+=("$field"); done < <(printf '%s\n' "$rows" | awk -F '\t' '{ for (i = 1; i <= NF; i++) print $i }')
[ "${#fields[@]}" = 9 ] || die "the row for $name has ${#fields[@]} fields, not 9"
expect() { [ "${fields[$1]}" = "$2" ] || die "the row for $name has ${fields[$1]:-nothing} as field $(($1 + 1)), not $2"; }
expect 0 "$platform"
expect 1 "$cpu"
expect 2 "$chromium"
expect 3 "$helium"
expect 4 "$helium_platform"
[[ "${fields[5]}" =~ ^[0-9a-f]{64}$ ]] || die "the row for $name has no 64-hex inputs digest"
expect 6 "series-base-$chromium-${helium:0:12}"
expect 7 "$name"
published=$(gh api "repos/${GITHUB_REPOSITORY:-ardia-browser/ardia}/releases/tags/${fields[6]}" --jq ".assets[] | select(.name == \"$name\" and .state == \"uploaded\") | .digest")
[[ "$published" =~ ^sha256:[0-9a-f]{64}$ ]] || die "${fields[6]} has no uploaded $name with a SHA-256 digest"
expect 8 "${published#sha256:}"
printf 'row=%s\n' "$rows"
