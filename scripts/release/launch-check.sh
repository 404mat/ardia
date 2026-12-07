#!/usr/bin/env bash
set -euo pipefail

usage="usage: [ARDIA_ARCH=arm64|x86_64] scripts/release/launch-check.sh <exported Ardia.app>  (an x86_64 app on an Apple Silicon Mac runs under Rosetta 2; without Rosetta the check is skipped once the executable is shown to have the x86_64 slice)"
app="${1:?$usage}"
. "$(dirname "$0")/lib.sh"
arch="$(mac_arch)" || exit 1

echo "==> Launch check"
host_arch="${LAUNCH_CHECK_HOST_ARCH:-$(uname -m)}"
if [ "$arch" = x86_64 ] && [ "$host_arch" != x86_64 ]; then
  executable="$app/Contents/MacOS/$(plutil -extract CFBundleExecutable raw "$app/Contents/Info.plist" 2>/dev/null || echo Ardia)"
  slices="$(lipo -archs "$executable" 2>/dev/null || true)"
  [[ " $slices " == *" $arch "* ]] || die "$executable is ${slices:-not Mach-O}, with no $arch slice for the $arch app"
  if ! arch -x86_64 /usr/bin/true >/dev/null 2>&1; then
    echo "SKIP  launch: this $host_arch Mac has no Rosetta 2 to run the $arch app (softwareupdate --install-rosetta --agree-to-license); its executable has the $arch slice ($slices)"
    codesign --verify --deep --strict "$app" || die "the app's signature doesn't verify"
    exit 0
  fi
  echo "the $arch app runs under Rosetta 2 on this $host_arch Mac"
fi
check_data="$(mktemp -d "${TMPDIR:-/tmp}/ac-release.XXXXXX")"
cleanup() {
  node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
try { await attach(process.argv[2]).quit({ graceful: false }); } catch {}
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null 2>&1 || true
  rm -rf "$check_data"
}
trap cleanup EXIT
launched="$(node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { launch } = await import(pathToFileURL(process.argv[1]).href);
const instance = await launch(process.argv[2], { data: process.argv[3], js: "none", ready: false, arch: process.argv[4] });
console.log(`pid ${instance.pid} port ${instance.port} data ${instance.data} log ${instance.log}`);
' "$root/scripts/lib/instance.mjs" "$app" "$check_data" "$arch")" || die "the app didn't start"
check_port="$(sed -n 's/^pid [0-9]* port \([0-9]*\) .*/\1/p' <<<"$launched")"
ubo_ok=0
if node "$root/scripts/lib/ubo-ready.mjs" "$check_port" 90; then ubo_ok=1; fi
sleep 5
node --input-type=module -e '
import { pathToFileURL } from "node:url";
const { attach } = await import(pathToFileURL(process.argv[1]).href);
const instance = attach(process.argv[2]);
await instance.quit({ graceful: true });
' "$root/scripts/lib/instance.mjs" "$check_data" >/dev/null || die "the app quit before the check ended"
codesign --verify --deep --strict "$app" || die "running the app changed its bundle"
[ "$ubo_ok" = 1 ] || die "uBlock Origin wasn't ready and blocking in the exported app (90 s)"
