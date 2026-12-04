#!/usr/bin/env bash
set -euo pipefail
out=$1
mkdir -p "$out"
{
 uname -a
 for path in /dev/uinput /dev/input /sys/class/input /sys/module/uinput; do
  if test -e "$path"; then ls -ld "$path"; else printf 'ABSENT %s\n' "$path"; fi
 done
 if test -f /proc/bus/input/devices; then cat /proc/bus/input/devices; fi
 if test -d /dev/input; then ls -l /dev/input; fi
 if test -d /sys/class/input; then
  for device in /sys/class/input/input*; do
   for field in name capabilities/ev capabilities/abs capabilities/key properties; do
    if test -f "$device/$field"; then printf '%s %s ' "$device" "$field"; cat "$device/$field"; fi
   done
  done
 fi
 if test -e /dev/uinput; then
  python3 - <<'PY'
import os
try:
 fd=os.open('/dev/uinput',os.O_WRONLY|os.O_NONBLOCK)
 print('uinput open with existing runner permissions: SUCCESS')
 os.close(fd)
except OSError as error:
 print('uinput open with existing runner permissions:',repr(error))
PY
 fi
} > "$out/linux-capability.txt" 2>&1
xvfb-run -a -s '-screen 0 1440x1000x24' bash -ec 'xinput list --long; xdpyinfo -queryExtensions' > "$out/x11-input-devices.txt" 2>&1
python3 -m unittest discover -s engine/ardiacore-desktop/tests -p test_input_hooks.py -v > "$out/desktop-input-hooks.log" 2>&1
python3 -m unittest discover -s engine/ardiacore-linux/tests -p test_gpui_wheel.py -v > "$out/linux-wheel-boundary.log" 2>&1
cat "$out/linux-capability.txt" "$out/desktop-input-hooks.log" "$out/linux-wheel-boundary.log"
