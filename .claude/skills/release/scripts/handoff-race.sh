#!/usr/bin/env bash
set -euo pipefail

usage="usage: handoff-race.sh <React Native app> <GPUI app>
  The race the GPUI app's start can lose: it checks the engine lock, then the React Native app takes the folder
  before the GPUI app's engine starts. ARDIA_TEST_ENGINE_GATE holds the GPUI app (a scratch instance) after its check
  until the React Native app is running on the same folder; then its engine hands the launch over and never starts.
  It must quit without writing: no onboarding.json for a folder that has a session but none (what it used to write
  before the engine owned the folder), no telemetry or control socket of its own, and no session save."
react_native="${1:?$usage}"
gpui="${2:?$usage}"
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/lib/harness.sh"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ac-handoff-race.XXXXXX")" && pwd -P)"
data="$work/data"
gate="$work/gate"
gpui_pid=""
cleanup() {
  "$harness_root/scripts/agent/ac" quit "$data" >/dev/null 2>&1 || true
  [ -n "$gpui_pid" ] && kill -KILL "$gpui_pid" 2>/dev/null || true
  rm -rf "$work"
}
trap cleanup EXIT
status=0
check() { if [ "$2" = 1 ]; then echo "PASS  $1${3:+  ($3)}"; else echo "FAIL  $1${3:+  ($3)}"; status=1; fi; }
copy() {
  ditto "$1" "$2"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier com.ardia.browser.handoffrace" "$2/Contents/Info.plist"
  codesign --force --deep --sign - "$2" 2>/dev/null
}
copy "$react_native" "$work/react-native/Ardia.app"
copy "$gpui" "$work/gpui/Ardia.app"

"$harness_root/scripts/agent/ac" launch "$work/react-native/Ardia.app" --data "$data" --js none --no-wait >/dev/null
deadline=$((SECONDS + 90))
until [ -f "$data/session.json" ] || [ $SECONDS -ge $deadline ]; do sleep 0.5; done
"$harness_root/scripts/agent/ac" quit "$data" >/dev/null
[ -f "$data/session.json" ] && ok=1 || ok=0
check "the React Native app left a session" $ok
rm -f "$data/onboarding.json"
listing() { (cd "$data" && find . -maxdepth 1 -mindepth 1 ! -name ardia.lock -exec shasum -a 256 {} \; 2>/dev/null; find . -maxdepth 1 -mindepth 1 -type d ! -name . -print) | LC_ALL=C sort; }
before_gpui="$(listing)"

gpui_exe="$work/gpui/Ardia.app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$work/gpui/Ardia.app/Contents/Info.plist")"
ARDIA_DATA_DIR="$data" ARDIA_BACKGROUND=1 ARDIA_TEST_ENGINE_GATE="$gate" RUST_LOG=info "$gpui_exe" > "$work/gpui.log" 2>&1 &
gpui_pid=$!
deadline=$((SECONDS + 60))
until grep -q "before the engine starts" "$work/gpui.log" 2>/dev/null || [ $SECONDS -ge $deadline ] || ! kill -0 "$gpui_pid" 2>/dev/null; do sleep 0.2; done
grep -q "before the engine starts" "$work/gpui.log" && ok=1 || ok=0
check "the GPUI app passed its lock check and waits at the gate" $ok "$(tail -2 "$work/gpui.log" | tr '\n' ' ' | cut -c1-200)"
at_gate="$(listing)"
written="$(diff <(printf '%s\n' "$before_gpui") <(printf '%s\n' "$at_gate") | sed -n 's/^> //p' | tr '\n' ';')"
check "before its engine owns the folder, the GPUI app has written nothing there but its own ardia.lock" "$([ -z "$written" ] && echo 1 || echo 0)" "$written"
[ ! -e "$data/onboarding.json" ] && ok=1 || ok=0
check "in particular no onboarding.json for a folder with a session and none" $ok

"$harness_root/scripts/agent/ac" launch "$work/react-native/Ardia.app" --data "$data" --js none --no-wait >/dev/null
deadline=$((SECONDS + 90))
until [ -S "$data/Chromium/SingletonSocket" ] || [ $SECONDS -ge $deadline ]; do sleep 0.5; done
holder="$(readlink "$data/Chromium/SingletonLock" 2>/dev/null || true)"
check "the React Native app now holds the engine lock" "$([ -n "$holder" ] && echo 1 || echo 0)" "$holder"

touch "$gate"
deadline=$((SECONDS + 90))
until ! kill -0 "$gpui_pid" 2>/dev/null || [ $SECONDS -ge $deadline ]; do sleep 0.2; done
if kill -0 "$gpui_pid" 2>/dev/null; then
  check "the GPUI app quits once its engine hands the launch over" 0 "still running after 90 s"
else
  wait "$gpui_pid" && code=0 || code=$?
  gpui_pid=""
  check "the GPUI app quits once its engine hands the launch over" 1 "exit $code"
fi
grep -q "the engine never started" "$work/gpui.log" && ok=1 || ok=0
check "it knew its engine never started, though ChromeMain returned 0" $ok
grep -qE "control socket|telemetry (on|started)|session saved" "$work/gpui.log" && ok=0 || ok=1
check "it started no control socket or telemetry and saved no session" $ok "$(grep -E "control socket|telemetry|session saved" "$work/gpui.log" | head -2 | tr '\n' ' ')"
exit $status
