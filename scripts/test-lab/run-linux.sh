#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: run-linux.sh [--host HOST] (--release TAG | --package FILE) [--modes x11,wayland] [--out DIR]
                    [--expected-version V] [--timeout-seconds N] [--require-ubo] [--provision]
  Smoke-tests a Linux GPUI x64 package (.tar.xz, .deb, .AppImage) in the Tart Ubuntu VM on a lab Mac: syncs this
  checkout's scripts/test-lab and scripts/linux and the package there, boots the VM, runs scripts/linux/smoke-gpui.mjs
  on X11 (Xvfb) and native Wayland (headless sway) in the guest, and pulls back results.json, smoke-gpui.md, logs and
  screenshots (x11/x11-page.png, wayland/wayland-*.png).
  --host HOST        ssh alias of the lab Mac (default ARDIA_LAB_HOST, or this Mac when unset or 'local')
  --release TAG      download Ardia-<version>-linux-x64.tar.xz from that GitHub release on the lab Mac (sha256-checked)
  --package FILE     a local package to copy over instead
  --provision        rerun the guest provisioning even when the guest already has its tools
  --out DIR          where the results land (default ARDIA_LAB_ROOT/results/<run id>, ARDIA_LAB_ROOT=~/test-lab)
  Prints the summary JSON last and exits non-zero when any mode failed."

host="" tag="" package="" modes="x11,wayland" out="" expected="" timeout=180 require_ubo=0 provision=0 run_id=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --host) host="${2:?--host needs a value}"; shift 2 ;;
    --release) tag="${2:?--release needs a value}"; shift 2 ;;
    --package) package="${2:?--package needs a value}"; shift 2 ;;
    --modes) modes="${2:?--modes needs a value}"; shift 2 ;;
    --out) out="${2:?--out needs a value}"; shift 2 ;;
    --expected-version) expected="${2:?--expected-version needs a value}"; shift 2 ;;
    --timeout-seconds) timeout="${2:?--timeout-seconds needs a value}"; shift 2 ;;
    --require-ubo) require_ubo=1; shift ;;
    --provision) provision=1; shift ;;
    --run-id) run_id="${2:?}"; shift 2 ;;
    -h | --help) echo "$usage"; exit 0 ;;
    *) echo "$usage" >&2; exit 2 ;;
  esac
done
[ -n "$tag" ] || [ -n "$package" ] || { echo "$usage" >&2; exit 2; }
[ -z "$tag" ] || [ -z "$package" ] || die "pass one of --release and --package"
[[ "$modes" =~ ^(x11|wayland)(,(x11|wayland))*$ ]] || die "--modes is a comma list of x11 and wayland, got '$modes'"
[[ "$timeout" =~ ^[0-9]+$ ]] || die "--timeout-seconds is a whole number"
[ -z "$tag" ] || { version="$(release_version "$tag")"; expected="${expected:-$version}"; }
if [ -n "$package" ]; then
  [ -f "$package" ] || die "no package at $package"
  case "$package" in *.tar.xz | *.deb | *.AppImage | *.rpm) ;; *) die "a Linux package is .tar.xz, .deb, .AppImage or .rpm: $package" ;; esac
fi
host="$(lab_host "$host")"
run_id="${run_id:-$(lab_run_id linux)}"
out="${out:-$lab_root/results/$run_id}"

forward=(--modes "$modes" --timeout-seconds "$timeout" --run-id "$run_id")
[ -z "$expected" ] || forward+=(--expected-version "$expected")
[ "$require_ubo" = 0 ] || forward+=(--require-ubo)
[ "$provision" = 0 ] || forward+=(--provision)

if [ "$host" != local ]; then
  remote="$lab_remote_root/runs/$run_id"
  note "syncing scripts to $host:$remote"
  lab_ssh "$host" "mkdir -p '$remote/repo' '$remote/out'"
  tar -C "$repo_root" -cf - scripts/test-lab scripts/linux | lab_ssh "$host" "tar -C '$remote/repo' -xf -"
  if [ -n "$package" ]; then
    note "copying $(basename "$package") to $host"
    lab_ssh "$host" "cat > '$remote/$(basename "$package")'" <"$package"
    forward+=(--package "$remote/$(basename "$package")")
  else
    forward+=(--release "$tag")
  fi
  status=0
  lab_ssh "$host" "cd ~ && '$remote/repo/scripts/test-lab/run-linux.sh' --out '$remote/out' $(printf '%q ' "${forward[@]}")" || status=$?
  mkdir -p "$out"
  lab_ssh "$host" "tar -C '$remote/out' -cf - ." | tar -C "$out" -xf -
  [ -z "$package" ] || lab_ssh "$host" "rm -f '$remote/$(basename "$package")'"
  note "results: $out"
  exit "$status"
fi

[ "$(uname -s)" = Darwin ] || die "the Linux VM runs on a Mac with Tart; pass --host"
vm="$test_lab_dir/linux-vm.sh"
if [ -n "$tag" ]; then
  package="$(fetch_release_asset "$tag" "Ardia-$version-linux-x64.tar.xz" "$lab_root/cache/releases/$tag")"
fi
mkdir -p "$out"
"$vm" up >&2
if [ "$provision" = 1 ] || ! "$vm" ssh 'for tool in node sway grim wtype Xvfb scrot convert; do command -v "$tool" || exit 1; done' >/dev/null 2>&1; then
  note "provisioning the guest"
  "$vm" provision >&2
fi
guest="/tmp/ardia-lab/$run_id"
note "copying $(basename "$package") and the smoke scripts into the guest"
"$vm" ssh "rm -rf /tmp/ardia-lab && mkdir -p '$guest/smoke' '$guest/out'"
"$vm" put "$package" "$guest/$(basename "$package")"
tar -C "$repo_root/scripts/linux" -cf - . | "$vm" ssh "tar -C '$guest/smoke' -xf -"
"$vm" put "$test_lab_dir/linux-guest-smoke.sh" "$guest/linux-guest-smoke.sh"
guest_args=(--package "$guest/$(basename "$package")" --smoke "$guest/smoke" --out "$guest/out" --modes "$modes" --timeout-seconds "$timeout")
[ -z "$expected" ] || guest_args+=(--expected-version "$expected")
[ "$require_ubo" = 0 ] || guest_args+=(--require-ubo)
status=0
"$vm" ssh "bash '$guest/linux-guest-smoke.sh' $(printf '%q ' "${guest_args[@]}")" >&2 || status=$?
"$vm" ssh "tar -C '$guest/out' -cf - ." | tar -C "$out" -xf -
"$vm" ssh "rm -rf '$guest'" || true
{
  echo "host=$(hostname -s) vm=$linux_vm package=$(basename "$package") expected=${expected:-any} run=$run_id"
  "$vm" ssh 'uname -srm; . /etc/os-release; echo "$PRETTY_NAME"; node --version' 2>/dev/null
} >"$out/environment.txt"
note "results: $out"
cat "$out/summary.json" 2>/dev/null || echo '{"ok":false,"error":"no summary.json"}'
exit "$status"
