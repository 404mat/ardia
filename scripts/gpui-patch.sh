#!/usr/bin/env bash
set -euo pipefail

usage() {
  cat <<'EOF'
Usage: scripts/gpui-patch.sh <command>

Rebuilds third_party/gpui from the bootstrap commit plus patches/gpui-liquid-glass.patch.

  apply DIR   write the bootstrap commit's third_party/gpui into DIR and apply the patch there
  write       regenerate patches/gpui-liquid-glass.patch from the current third_party/gpui,
              keeping the patch's header
  check       apply the patch to a fresh bootstrap copy, require it to match third_party/gpui
              exactly (diff -r, and the same files executable), and require it to reverse-apply
              cleanly to the tree
EOF
}

root=$(git rev-parse --show-toplevel)
base=f3502a2ed
patch="$root/patches/gpui-liquid-glass.patch"
excludes=(--exclude .DS_Store --exclude target)
scratch=""
trap '[[ -z "$scratch" ]] || rm -rf "$scratch"' EXIT

bootstrap_into() {
  mkdir -p "$1"
  git -C "$root" archive "$base" third_party/gpui | tar -x -C "$1"
}

apply_into() {
  local dir=$1
  if [[ -e "$dir/third_party/gpui" ]]; then
    echo "gpui-patch: $dir/third_party/gpui already exists" >&2
    exit 1
  fi
  bootstrap_into "$dir"
  git init -q "$dir"
  git -C "$dir" apply --whitespace=nowarn "$patch"
}

write_patch() {
  scratch=$(mktemp -d)
  bootstrap_into "$scratch"
  git init -q "$scratch"
  git -C "$scratch" add -A
  git -C "$scratch" -c user.name=gpui-patch -c user.email=gpui-patch@localhost commit -q -m base
  rsync -a --delete "${excludes[@]}" "$root/third_party/gpui/" "$scratch/third_party/gpui/"
  git -C "$scratch" add -A
  {
    sed '/^diff --git /,$d' "$patch"
    git -C "$scratch" diff --cached --binary --full-index -M
  } > "$patch.new"
  mv "$patch.new" "$patch"
  echo "gpui-patch: wrote $patch"
}

executables_in() {
  (cd "$1" && find . \( -name .DS_Store -o -name target \) -prune -o -type f -perm -u+x -print | LC_ALL=C sort)
}

check_patch() {
  scratch=$(mktemp -d)
  apply_into "$scratch"
  diff -r "${excludes[@]}" "$scratch/third_party/gpui" "$root/third_party/gpui"
  diff <(executables_in "$scratch/third_party/gpui") <(executables_in "$root/third_party/gpui")
  git -C "$root" apply -R --check "$patch"
  echo "gpui-patch: the patch reproduces third_party/gpui"
}

case "${1:-}" in
  apply)
    [[ $# -eq 2 ]] || { usage >&2; exit 2; }
    apply_into "$2"
    echo "gpui-patch: wrote $2/third_party/gpui"
    ;;
  write) write_patch ;;
  check) check_patch ;;
  -h | --help) usage ;;
  *) usage >&2; exit 2 ;;
esac
