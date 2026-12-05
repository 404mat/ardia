#!/usr/bin/env bash
set -euo pipefail
taskDir=$1
modal=$2
openbox >"$taskDir/wm-$modal.log" 2>&1 &
wm=$!
trap 'kill "$wm" 2>/dev/null || true' EXIT
ready=0
for attempt in {1..20}; do
  owner=$(xprop -root _NET_SUPPORTING_WM_CHECK 2>/dev/null || true)
  if [[ $owner == *"window id #"* ]]; then ready=1; break; fi
  sleep 0.1
done
[[ $ready == 1 ]]
/usr/bin/python3 scripts/ci/parity-app-features.py --app /usr/lib/ardia --out "$taskDir/results/$modal" --visible-isolated --correction "$modal" --source-label portable-app-60bac8ab91c0e683183cd89e163d79097e0d2b00-app-run-47458772340-native-run-47422053757
