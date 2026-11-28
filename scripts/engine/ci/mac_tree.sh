#!/usr/bin/env bash
# The Mac engine tree between CI runs, carried by the Actions cache (macOS runners have no sticky disks). The tree is
# packed into part directories under <parts>, one cache entry each, as zstd'd pax tars that keep nanosecond mtimes and
# modes:
#   base-1 … base-6  the tree as the seed's first job left it, out/ aside, split into 3 GiB pieces
#   overlay          every entry whose type, mode, size, mtime or link target differs from the base's listing
#   out              out/Release_GN_arm64 with siso's state, its logs aside
#   listing          every entry of the saved tree, so restore removes what was deleted since the base and checks the
#                    tree it rebuilt is the one that was saved
# <parts>/index.json names each part's cache key and SHA-256; the workflow saves it last, under the key
# <prefix>-index-<run>, and restores the newest one, so a reader sees a whole saved set or the one before it.
#
#   mac_tree.sh prefix --generation <g>                         print prefix=engine-mac-<g>-<xcode build>-<sdk>
#   mac_tree.sh keys --parts <dir>                              print each part's cache key from index.json
#   mac_tree.sh unpack --root <dir> --parts <dir>               check every part, rebuild the tree, fix siso's mtimes
#   mac_tree.sh pack --root <dir> --parts <dir> --prefix <p> --run <id> --commit <sha> [--base] [--complete]
#                                                               write the parts and index.json; --base packs a new base
#                                                               (the seed), --complete marks the tree buildable
#   mac_tree.sh prune --prefix <p> --keep <index.json>...       delete this repo's cache entries under <p> that no
#                                                               kept index names (GH_TOKEN with actions: write)
set -euo pipefail
cmd=${1:-}; shift || true
root="" parts="" prefix="" run="" commit="" generation="" new_base=0 complete=false keep=()
while [ $# -gt 0 ]; do
  case "$1" in
    --root) root=$2; shift 2 ;;
    --parts) parts=$2; shift 2 ;;
    --prefix) prefix=$2; shift 2 ;;
    --run) run=$2; shift 2 ;;
    --commit) commit=$2; shift 2 ;;
    --generation) generation=$2; shift 2 ;;
    --base) new_base=1; shift ;;
    --complete) complete=true; shift ;;
    --keep) keep+=("$2"); shift 2 ;;
    -h | --help) awk 'NR == 1 { next } /^#/ { sub(/^# ?/, ""); print; next } { exit }' "$0"; exit 0 ;;
    *) echo "mac_tree: unknown argument $1" >&2; exit 64 ;;
  esac
done
here=$(cd "$(dirname "$0")" && pwd)
out_rel=chromium_git/chromium/src/out/Release_GN_arm64
slots=6
piece=3g
sha() { shasum -a 256 "$1" | awk '{ print $1 }'; }
need_zstd() { command -v zstd >/dev/null || brew install -q zstd; }
pack_list() { bsdtar --format pax --no-mac-metadata -cf - -C "$root" -T "$1" | zstd -3 -T0 -q -o "$2"; }

case "$cmd" in
  prefix)
    [ -n "$generation" ] || { echo "mac_tree: --generation is required" >&2; exit 64; }
    xcode=$(xcodebuild -version | awk '/Build version/ { print $3 }')
    sdk=$(xcrun --sdk macosx --show-sdk-version)
    echo "prefix=engine-mac-$generation-$xcode-$sdk"
    ;;
  keys)
    python3 -I "$here/snapshot_index.py" keys "$parts/index.json"
    ;;
  unpack)
    : "${root:?}" "${parts:?}"
    need_zstd
    [ ! -e "$root" ] || [ -z "$(ls -A "$root")" ] || { echo "mac_tree: $root isn't empty" >&2; exit 1; }
    if ! mkdir -p "$root" 2>/dev/null; then
      sudo mkdir -p "$root"
      sudo chown "$(id -u):$(id -g)" "$root"
    fi
    python3 -I "$here/snapshot_index.py" verify --index "$parts/index.json" --parts "$parts"
    python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part base | tr '\n' '\0' |
      xargs -0 cat | zstd -d -T0 -q | bsdtar -xpf - --no-same-owner -C "$root"
    for part in overlay out; do
      zstd -d -T0 -q -c "$(python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part "$part")" |
        bsdtar -xpf - --no-same-owner -C "$root"
    done
    zstd -d -q -c "$(python3 -I "$here/snapshot_index.py" files --index "$parts/index.json" --parts "$parts" --part listing)" >"$parts/listing.tsv"
    python3 -I "$here/snapshot_index.py" reconcile --root "$root" --listing "$parts/listing.tsv"
    if [ -f "$root/$out_rel/.siso_fs_state" ]; then
      python3 -I "$here/mtime_rescue.py" --out "$root/$out_rel"
    fi
    ;;
  pack)
    : "${root:?}" "${parts:?}" "${prefix:?}" "${run:?}" "${commit:?}"
    need_zstd
    rm -rf "$parts" && mkdir -p "$parts"
    work=$parts/.work
    mkdir -p "$work"
    if [ "$new_base" = 1 ]; then
      python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel" >"$root/.ardia-ci-base-listing.tsv"
      cut -f1 "$root/.ardia-ci-base-listing.tsv" >"$work/base.list"
      pack_list "$work/base.list" "$work/base.tar.zst"
      base_sha=$(sha "$work/base.tar.zst")
      (cd "$work" && split -b "$piece" -a 1 base.tar.zst base.piece.)
      count=$(ls "$work"/base.piece.* | wc -l | tr -d ' ')
      [ "$count" -le "$slots" ] || { echo "mac_tree: the base needs $count pieces, more than $slots slots" >&2; exit 1; }
      i=1
      for piece_file in "$work"/base.piece.*; do
        mkdir -p "$parts/base-$i" && mv "$piece_file" "$parts/base-$i/piece"
        i=$((i + 1))
      done
      rm -f "$work/base.tar.zst"
      printf '%s\t%s\n' "$base_sha" "$count" >"$root/.ardia-ci-base.tsv"
    fi
    IFS=$'\t' read -r base_sha count <"$root/.ardia-ci-base.tsv"
    python3 -I "$here/snapshot_index.py" list --root "$root" --exclude "$out_rel/siso_" >"$work/listing.tsv"
    python3 -I "$here/snapshot_index.py" overlay --base "$root/.ardia-ci-base-listing.tsv" --now "$work/listing.tsv" \
      --exclude "$out_rel" >"$work/overlay.list"
    (cd "$root" && find "$out_rel" \( -type f -o -type l \) ! -name 'siso_*' -print 2>/dev/null) >"$work/out.list" || true
    mkdir -p "$parts/overlay" "$parts/out" "$parts/listing"
    pack_list "$work/overlay.list" "$parts/overlay/part.tar.zst"
    pack_list "$work/out.list" "$parts/out/part.tar.zst"
    zstd -q -19 -T0 -o "$parts/listing/listing.zst" "$work/listing.tsv"
    python3 -I "$here/snapshot_index.py" index --prefix "$prefix" --run "$run" --commit "$commit" --complete "$complete" \
      --base-sha "$base_sha" --base-count "$count" --base-new "$new_base" --parts "$parts" >"$parts/index.json"
    rm -rf "$work"
    ;;
  prune)
    : "${prefix:?}" "${GH_TOKEN:?}"
    [ ${#keep[@]} -gt 0 ] || { echo "mac_tree: prune needs --keep" >&2; exit 64; }
    gh_repo=${GITHUB_REPOSITORY:?}
    for index in "${keep[@]}"; do
      python3 -I "$here/snapshot_index.py" keys "$index" | sed -n 's/^[a-z0-9]*=//p'
      python3 -I -c 'import json,sys; d=json.load(open(sys.argv[1])); print(d["prefix"] + "-index-" + d["run"])' "$index"
    done | sort -u >"$RUNNER_TEMP/keep-keys.txt"
    gh api --paginate "repos/$gh_repo/actions/caches?key=$prefix-&per_page=100" --jq '.actions_caches[] | "\(.id) \(.key)"' |
      while read -r id key; do
        grep -qxF "$key" "$RUNNER_TEMP/keep-keys.txt" && continue
        case "$key" in "$prefix"-*) gh api -X DELETE "repos/$gh_repo/actions/caches/$id" >/dev/null && echo "pruned $key" ;; esac
      done
    ;;
  *) echo "usage: mac_tree.sh prefix|keys|unpack|pack|prune (--help)" >&2; exit 64 ;;
esac
