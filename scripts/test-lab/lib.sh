#!/usr/bin/env bash
export PATH="/opt/homebrew/bin:/usr/local/bin:$PATH" COPYFILE_DISABLE=1

test_lab_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
repo_root="$(cd "$test_lab_dir/../.." && pwd -P)"
lab_root="${ARDIA_LAB_ROOT:-$HOME/test-lab}"
lab_remote_root="${ARDIA_LAB_REMOTE_ROOT:-test-lab}"
linux_vm="${ARDIA_LAB_LINUX_VM:-ardia-linux-test}"
linux_vm_key="${ARDIA_LAB_VM_KEY:-$HOME/.ssh/vm_ed25519}"
linux_vm_user="${ARDIA_LAB_VM_USER:-admin}"
release_repo="${ARDIA_LAB_RELEASE_REPO:-ardia-browser/ardia}"
export test_lab_dir repo_root lab_root lab_remote_root linux_vm linux_vm_key linux_vm_user release_repo

die() { echo "error: $*" >&2; exit 1; }
note() { echo "==> $*" >&2; }

lab_host() {
  local host="${1:-${ARDIA_LAB_HOST:-}}"
  case "$host" in
    "" | local | localhost) echo local ;;
    -*) die "a lab host is an ssh alias, got '$host'" ;;
    *) echo "$host" ;;
  esac
}

lab_ssh() {
  local host="$1"
  shift
  ssh -o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=30 "$host" "$@"
}

lab_run_id() { echo "${1:-run}-$(date -u +%Y%m%dT%H%M%SZ)-$$"; }

release_version() {
  local tag="$1"
  [[ "$tag" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[A-Za-z0-9.]+)?$ ]] || die "a release tag looks like v0.2.51 or v0.2.51-nightly.3, got '$tag'"
  echo "${tag#v}"
}

release_url() { echo "https://github.com/$release_repo/releases/download/$1/$2"; }

release_digest() {
  local tag="$1" name="$2"
  curl -fsSL --retry 3 "https://api.github.com/repos/$release_repo/releases/tags/$tag" \
    | python3 -I -c 'import json, sys; name = sys.argv[1]; print(next((a.get("digest") or "" for a in json.load(sys.stdin)["assets"] if a["name"] == name), "").removeprefix("sha256:"))' "$name"
}

fetch_release_asset() {
  local tag="$1" name="$2" dest_dir="$3" file sum
  mkdir -p "$dest_dir"
  file="$dest_dir/$name"
  if [ ! -s "$file.sha256" ]; then
    if curl -fsSL --retry 3 -o "$file.sha256.part" "$(release_url "$tag" "$name.sha256")" 2>/dev/null; then
      mv "$file.sha256.part" "$file.sha256"
    else
      rm -f "$file.sha256.part"
      sum="$(release_digest "$tag" "$name")" || sum=""
      [ -n "$sum" ] || die "release $tag publishes neither $name.sha256 nor a GitHub digest for $name"
      echo "$sum  $name" >"$file.sha256"
    fi
  fi
  if [ ! -s "$file" ]; then
    note "downloading $name ($tag)"
    curl -fsSL --retry 3 -o "$file.part" "$(release_url "$tag" "$name")" || die "couldn't download $name from $tag"
    mv "$file.part" "$file"
  fi
  sum="$(awk '{print $1; exit}' "$file.sha256")"
  [ "$(shasum -a 256 "$file" | awk '{print $1}')" = "$sum" ] || { rm -f "$file" "$file.sha256"; die "$name doesn't match its published sha256"; }
  echo "$file"
}
