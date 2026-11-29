#!/usr/bin/env bash
set -euo pipefail

usage="usage: handoff-race.sh <React Native app> <GPUI app>
  The race the GPUI app's start can lose: it checks the engine lock, then the React Native app takes the folder
  before the GPUI app's engine starts. ARDIA_TEST_ENGINE_GATE holds the GPUI app (a scratch instance) after its check
  until the React Native app is running on the same folder; then its engine hands the launch over and never starts.
  It must quit without writing: no onboarding.json for a folder that has a session but none (what it used to write
  before the engine owned the folder), no telemetry or control socket of its own, no session save, and no adoption:
  ARDIA_TEST_ADOPT=1 makes this scratch instance adopt the folder like an installed copy, so its copy of the React
  Native documents stays partial until its engine owns the folder, and is dropped when it never does.
  Then the second race: the React Native app writes after the GPUI app's first copy and quits before the GPUI
  engine starts. The GPUI app owns the folder then, so it must commit a copy holding that write, not the older one."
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
quit_pid() {
  local pid="$1" deadline
  osascript -l JavaScript -e "ObjC.import('AppKit'); const a = \$.NSRunningApplication.runningApplicationWithProcessIdentifier($pid); a.isNil() ? 'none' : a.terminate" >/dev/null 2>&1 || true
  deadline=$((SECONDS + 15))
  while kill -0 "$pid" 2>/dev/null && [ $SECONDS -lt $deadline ]; do sleep 0.2; done
  kill -0 "$pid" 2>/dev/null && kill -TERM "$pid" 2>/dev/null
  deadline=$((SECONDS + 5))
  while kill -0 "$pid" 2>/dev/null && [ $SECONDS -lt $deadline ]; do sleep 0.2; done
  kill -KILL "$pid" 2>/dev/null || true
}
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
listing() {
  (
    cd "$data" || exit 1
    find . -type f ! -path ./ardia.lock ! -path './Backups/*' -exec shasum -a 256 {} + 2>/dev/null
    find . -mindepth 1 -type d ! -path ./Backups ! -path './Backups/*' -print
    find . -type l ! -path './Backups/*' -print | while IFS= read -r link; do printf 'link %s -> %s\n' "$link" "$(readlink "$link")"; done
  ) | LC_ALL=C sort
}
before_gpui="$(listing)"

gpui_exe="$work/gpui/Ardia.app/Contents/MacOS/$(/usr/libexec/PlistBuddy -c 'Print :CFBundleExecutable' "$work/gpui/Ardia.app/Contents/Info.plist")"
ARDIA_DATA_DIR="$data" ARDIA_BACKGROUND=1 ARDIA_TEST_ENGINE_GATE="$gate" ARDIA_TEST_ADOPT=1 RUST_LOG=info "$gpui_exe" > "$work/gpui.log" 2>&1 &
gpui_pid=$!
deadline=$((SECONDS + 60))
until grep -q "before the engine starts" "$work/gpui.log" 2>/dev/null || [ $SECONDS -ge $deadline ] || ! kill -0 "$gpui_pid" 2>/dev/null; do sleep 0.2; done
grep -q "before the engine starts" "$work/gpui.log" && ok=1 || ok=0
check "the GPUI app passed its lock check and waits at the gate" $ok "$(tail -2 "$work/gpui.log" | tr '\n' ' ' | cut -c1-200)"
at_gate="$(listing)"
written="$(diff <(printf '%s\n' "$before_gpui") <(printf '%s\n' "$at_gate") | sed -n -E 's/^([<>]) /\1 /p' | tr '\n' ';')"
check "before its engine owns the folder, the GPUI app has written nothing anywhere in it, profiles included, but its own ardia.lock and Backups" "$([ -z "$written" ] && echo 1 || echo 0)" "$written"
backups_at_gate="$(ls -A "$data/Backups" 2>/dev/null | tr '\n' ' ')"
[[ "$backups_at_gate" == .partial-react-native-* ]] && [ "$(ls -A "$data/Backups" | wc -l | tr -d ' ')" = 1 ] && [ ! -e "$data/gpui-adopted.json" ] && ok=1 || ok=0
check "its copy of the React Native documents is still partial, with no adoption marker" $ok "${backups_at_gate:-no Backups}"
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
left="$(ls -A "$data/Backups" 2>/dev/null | tr '\n' ' ')"
[ ! -e "$data/gpui-adopted.json" ] && [ -z "$left" ] && ok=1 || ok=0
check "it dropped its partial copy and wrote no adoption marker" $ok "${left:-}$([ -e "$data/gpui-adopted.json" ] && echo ' marker written')"

"$harness_root/scripts/agent/ac" quit "$data" >/dev/null
gate2="$work/gate2"
ARDIA_DATA_DIR="$data" ARDIA_BACKGROUND=1 ARDIA_TEST_ENGINE_GATE="$gate2" ARDIA_TEST_ADOPT=1 RUST_LOG=info "$gpui_exe" > "$work/gpui2.log" 2>&1 &
gpui_pid=$!
deadline=$((SECONDS + 60))
until grep -q "before the engine starts" "$work/gpui2.log" 2>/dev/null || [ $SECONDS -ge $deadline ] || ! kill -0 "$gpui_pid" 2>/dev/null; do sleep 0.2; done
grep -q "before the engine starts" "$work/gpui2.log" && ok=1 || ok=0
check "a second GPUI start made its copy and waits at the gate" $ok "$(tail -2 "$work/gpui2.log" | tr '\n' ' ' | cut -c1-200)"
"$harness_root/scripts/agent/ac" launch "$work/react-native/Ardia.app" --data "$data" --js none --no-wait >/dev/null
deadline=$((SECONDS + 90))
until [ -S "$data/Chromium/SingletonSocket" ] || [ $SECONDS -ge $deadline ]; do sleep 0.5; done
second_holder="$(readlink "$data/Chromium/SingletonLock" 2>/dev/null || true)"
printf '{"writtenBy":"react-native","after":"the GPUI copy"}' > "$data/late-react-native.json"
"$harness_root/scripts/agent/ac" quit "$data" >/dev/null
deadline=$((SECONDS + 60))
until [ ! -L "$data/Chromium/SingletonLock" ] || [ $SECONDS -ge $deadline ]; do sleep 0.2; done
check "the React Native app held the folder, wrote after the GPUI copy and quit" "$([ -n "$second_holder" ] && [ "$second_holder" != "$holder" ] && [ ! -L "$data/Chromium/SingletonLock" ] && echo 1 || echo 0)" "${second_holder:-never held it}"
touch "$gate2"
deadline=$((SECONDS + 90))
until grep -q "React Native documents in" "$work/gpui2.log" 2>/dev/null || [ $SECONDS -ge $deadline ] || ! kill -0 "$gpui_pid" 2>/dev/null; do sleep 0.2; done
kept="$(grep -m1 "React Native documents in" "$work/gpui2.log" || true)"
check "once its engine owned the folder, it committed the copy and noticed the later write" "$([[ "$kept" == *"copied again"* ]] && echo 1 || echo 0)" "$(echo "${kept:-no commit}" | cut -c1-220)"
backup="$(python3 -I -c 'import json,sys; print(json.load(open(sys.argv[1]))["backup"])' "$data/gpui-adopted.json" 2>/dev/null || true)"
cmp -s "$data/late-react-native.json" "$data/${backup:-none}/late-react-native.json" && ok=1 || ok=0
check "the committed copy holds what the React Native app wrote last" $ok "${backup:-no marker}"
quit_pid "$gpui_pid"
gpui_pid=""
exit $status
