#!/usr/bin/env bash
set -euo pipefail
. "$(dirname "$0")/lib.sh"

usage="usage: run-macos.sh [--host HOST] (--release TAG | --dmg FILE | --app DIR) [--arch arm64|x86_64] [--out DIR]
                    [--expected-version V] [--no-launch-check] [--keep]
  Tests a macOS Ardia build as a hidden instance on a lab Mac (or this Mac): copies the app out of the .dmg into a
  scratch run dir, runs scripts/test-lab/macos-check.mjs (open -g -n --arch, ARDIA_BACKGROUND=1, ARDIA_TEST_INPUT=1, a
  short scratch ARDIA_DATA_DIR under ~, control-socket hello/status/new_tab/input/quit, focus and architecture checks)
  and scripts/release/launch-check.sh (uBlock Origin ready, signature intact), then pulls back results.
  --host HOST        ssh alias of the lab Mac (default ARDIA_LAB_HOST, or this Mac when unset or 'local')
  --release TAG      download Ardia-<version>[-x86_64].dmg from that GitHub release (sha256-checked)
  --arch ARCH        arm64 (default) or x86_64, which runs under Rosetta 2 and needs an x86_64 slice
  --keep             keep the scratch app copy and data dir
  Never launches or touches an app under /Applications. Prints the summary JSON last."

host="" tag="" dmg="" app="" arch="arm64" out="" expected="" launch_check=1 keep=0 run_id=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --host) host="${2:?--host needs a value}"; shift 2 ;;
    --release) tag="${2:?--release needs a value}"; shift 2 ;;
    --dmg) dmg="${2:?--dmg needs a value}"; shift 2 ;;
    --app) app="${2:?--app needs a value}"; shift 2 ;;
    --arch) arch="${2:?--arch needs a value}"; shift 2 ;;
    --out) out="${2:?--out needs a value}"; shift 2 ;;
    --expected-version) expected="${2:?--expected-version needs a value}"; shift 2 ;;
    --no-launch-check) launch_check=0; shift ;;
    --keep) keep=1; shift ;;
    --run-id) run_id="${2:?}"; shift 2 ;;
    -h | --help) echo "$usage"; exit 0 ;;
    *) echo "$usage" >&2; exit 2 ;;
  esac
done
sources=0
for given in "$tag" "$dmg" "$app"; do [ -z "$given" ] || sources=$((sources + 1)); done
[ "$sources" = 1 ] || { echo "$usage" >&2; exit 2; }
case "$arch" in arm64 | x86_64) ;; *) die "--arch is arm64 or x86_64, got '$arch'" ;; esac
[ -z "$tag" ] || { version="$(release_version "$tag")"; expected="${expected:-$version}"; }
[ -z "$dmg" ] || [ -f "$dmg" ] || die "no dmg at $dmg"
if [ -n "$app" ]; then
  app="${app%/}"
  [ -d "$app/Contents" ] || die "no app bundle at $app"
  case "$(cd "$(dirname "$app")" && pwd -P)/$(basename "$app")" in /Applications/*) die "never an installed app: $app" ;; esac
fi
host="$(lab_host "$host")"
run_id="${run_id:-$(lab_run_id "macos-$arch")}"
out="${out:-$lab_root/results/$run_id}"

forward=(--arch "$arch" --run-id "$run_id")
[ -z "$expected" ] || forward+=(--expected-version "$expected")
[ "$launch_check" = 1 ] || forward+=(--no-launch-check)
[ "$keep" = 0 ] || forward+=(--keep)

if [ "$host" != local ]; then
  remote="$lab_remote_root/runs/$run_id"
  note "syncing scripts to $host:$remote"
  lab_ssh "$host" "mkdir -p '$remote/repo' '$remote/out'"
  tar -C "$repo_root" -cf - scripts version.env engine/engine-key.sh | lab_ssh "$host" "tar -C '$remote/repo' -xf -"
  if [ -n "$tag" ]; then
    forward+=(--release "$tag")
  else
    source_path="${dmg:-$app}"
    note "copying $(basename "$source_path") to $host"
    tar -C "$(dirname "$source_path")" -cf - "$(basename "$source_path")" | lab_ssh "$host" "tar -C '$remote' -xf -"
    if [ -n "$dmg" ]; then forward+=(--dmg "$remote/$(basename "$dmg")"); else forward+=(--app "$remote/$(basename "$app")"); fi
  fi
  status=0
  lab_ssh "$host" "cd ~ && '$remote/repo/scripts/test-lab/run-macos.sh' --out '$remote/out' $(printf '%q ' "${forward[@]}")" || status=$?
  mkdir -p "$out"
  lab_ssh "$host" "tar -C '$remote/out' -cf - ." | tar -C "$out" -xf -
  [ "$keep" = 1 ] || lab_ssh "$host" "rm -rf '$remote/repo' '$remote/$(basename "${dmg:-${app:-none}}")'"
  note "results: $out"
  exit "$status"
fi

[ "$(uname -s)" = Darwin ] || die "run-macos.sh runs on a Mac"
run_dir="$lab_root/runs/$run_id"
data_dir="$HOME/.ardia-lab/${run_id: -12}"
mkdir -p "$run_dir" "$out"
mount_point=""
cleanup() {
  [ -z "$mount_point" ] || hdiutil detach -quiet -force "$mount_point" >/dev/null 2>&1 || true
  if [ "$keep" = 0 ]; then rm -rf "$run_dir/Ardia.app" "$data_dir" "$data_dir-app"; fi
}
trap cleanup EXIT

if [ -n "$tag" ]; then
  suffix=""
  [ "$arch" = arm64 ] || suffix="-$arch"
  dmg="$(fetch_release_asset "$tag" "Ardia-$version$suffix.dmg" "$lab_root/cache/releases/$tag")" || {
    [ "$arch" = arm64 ] || die "release $tag has no Ardia-$version$suffix.dmg (an x86_64 build); pass --dmg or --app with an x86_64 or universal build"
    exit 1
  }
fi
if [ -n "$dmg" ]; then
  mount_point="$run_dir/mnt"
  mkdir -p "$mount_point"
  hdiutil attach -quiet -nobrowse -readonly -noautoopen -mountpoint "$mount_point" "$dmg" || die "couldn't attach $dmg"
  bundle="$(find "$mount_point" -maxdepth 1 -name '*.app' -type d | head -1)"
  [ -n "$bundle" ] || die "$dmg holds no .app"
  ditto "$bundle" "$run_dir/Ardia.app"
  hdiutil detach -quiet "$mount_point" && mount_point=""
  app="$run_dir/Ardia.app"
fi

note "hidden-instance check ($arch) of $app"
check_args=(--app "$app" --data "$data_dir" --out "$out/macos-check" --arch "$arch")
[ -z "$expected" ] || check_args+=(--expected-version "$expected")
check_status=0
node "$test_lab_dir/macos-check.mjs" "${check_args[@]}" >&2 || check_status=$?

launch_status=skipped
if [ "$launch_check" = 1 ]; then
  note "release launch check ($arch)"
  if ARDIA_ARCH="$arch" "$repo_root/scripts/release/launch-check.sh" "$app" >"$out/launch-check.log" 2>&1; then
    launch_status=0
  else
    launch_status=$?
  fi
  tail -3 "$out/launch-check.log" >&2
fi

rosetta=false
arch -x86_64 /usr/bin/true >/dev/null 2>&1 && rosetta=true
ok=false
if [ "$check_status" = 0 ] && { [ "$launch_status" = 0 ] || [ "$launch_status" = skipped ]; }; then ok=true; fi
printf '{"ok":%s,"host":"%s","host_arch":"%s","macos":"%s","rosetta":%s,"arch":"%s","macos_check_exit":%s,"launch_check":"%s"}\n' \
  "$ok" "$(hostname -s)" "$(uname -m)" "$(sw_vers -productVersion)" "$rosetta" "$arch" "$check_status" "$launch_status" >"$out/summary.json"
note "results: $out"
cat "$out/summary.json"
[ "$ok" = true ]
