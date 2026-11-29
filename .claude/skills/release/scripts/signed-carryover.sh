#!/usr/bin/env bash
set -euo pipefail

usage="usage: signed-carryover.sh <React Native app> <GPUI app>
  The carry-over on the real keychain: both apps signed with one Developer ID identity under one test bundle id,
  started as installed copies (no ARDIA_DATA_DIR, so no mock keychain and no DevTools) in a fake home, with a
  throwaway keychain as the default. The React Native app creates the Ardia Safe Storage item and stores a cookie
  encrypted with it; the GPUI app must decrypt that cookie, which the local server sees in its next request.
  CI only (SMOKE_REAL_IDENTITY=1 on GitHub Actions): it changes the user's default keychain for the run."
react_native="${1:?$usage}"
gpui="${2:?$usage}"
here="$(cd "$(dirname "$0")" && pwd)"
. "$here/lib/harness.sh"
. "$harness_root/scripts/release/keychains.sh"
if [ "${SMOKE_REAL_IDENTITY:-0}" != 1 ] || [ -z "${GITHUB_ACTIONS:-}" ]; then
  echo "SKIP  the carry-over on the real keychain (CI only: it sets a throwaway keychain as the default)"
  exit 0
fi
test_id="com.ardia.browser.signedcarry"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ac-signed-carry.XXXXXX")" && pwd -P)"
keychain="$work/carry.keychain-db"
keychain_password="$(openssl rand -hex 16)"
if [ -n "${SIGNED_CARRY_RESTORE:-}" ]; then
  restore_file="$SIGNED_CARRY_RESTORE"
  [ -s "$restore_file" ] || { echo "error: no keychain snapshot at $restore_file: the workflow takes it before it imports the smoke identity" >&2; exit 1; }
else
  restore_file="$work/keychains.restore"
  save_keychains "$restore_file"
fi
server=""
cleanup() {
  for pid in $(pgrep -f "^$work/" 2>/dev/null || true); do kill -KILL "$pid" 2>/dev/null || true; done
  [ -n "$server" ] && { kill "$server"; wait "$server"; } 2>/dev/null || true
  restore_keychains "$restore_file" || true
  security delete-keychain "$keychain" 2>/dev/null || true
  defaults delete "$test_id" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT
status=0
check() { if [ "$2" = 1 ]; then echo "PASS  $1${3:+  ($3)}"; else echo "FAIL  $1${3:+  ($3)}"; status=1; fi; }

security create-keychain -p "$keychain_password" "$keychain"
security set-keychain-settings -lut 3600 "$keychain"
security unlock-keychain -p "$keychain_password" "$keychain"
identity="$(signing_identity)"
if [ "$identity" = - ]; then
  echo "SKIP  the carry-over on the real keychain: it needs copies signed by an Apple identity with a team (SMOKE_CERTIFICATE_P12), and this run signs ad hoc, which uses the mock keychain"
  exit 0
fi

plain_entitlements="$work/plain.entitlements"
cat > "$plain_entitlements" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>com.apple.security.automation.apple-events</key>
	<true/>
	<key>com.apple.security.device.camera</key>
	<true/>
	<key>com.apple.security.device.audio-input</key>
	<true/>
</dict>
</plist>
PLIST
copy_as_test() {
  local from="$1" to="$2"
  ditto "$from" "$to"
  rm -f "$to/Contents/embedded.provisionprofile"
  /usr/libexec/PlistBuddy -c "Set :CFBundleIdentifier $test_id" -c "Set :CFBundleName Ardia Signed Carry" "$to/Contents/Info.plist"
  codesign --force --timestamp=none --options runtime --entitlements "$plain_entitlements" --sign "$identity" "$to"
  codesign --verify --deep --strict "$to"
}
copy_as_test "$react_native" "$work/react-native/Ardia.app"
copy_as_test "$gpui" "$work/gpui/Ardia.app"
isolate_keychain "$keychain"
swiftc -O "$here/quit.swift" -o "$work/quit" 2>/dev/null

mkdir -p "$work/home/Library/Application Support/$test_id" "$work/www"
printf '{"version":1,"completedAt":1,"introMusicMuted":true}' > "$work/home/Library/Application Support/$test_id/onboarding.json"
python3 -I -u - "$work/www/requests.log" > "$work/server.port" 2>"$work/server.err" <<'PY' &
import http.server, sys
log = open(sys.argv[1], "a", buffering=1)
class Page(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        log.write(f"{self.path} cookie={self.headers.get('Cookie', '')}\n")
        self.send_response(200)
        if self.path.startswith("/set"):
            self.send_header("Set-Cookie", "signed_carry=yes; Max-Age=31536000; Path=/")
        self.send_header("Content-Type", "text/html")
        self.end_headers()
        seen = f'<img src="/seen{self.path}">'.encode() if not self.path.startswith("/seen") else b""
        self.wfile.write(b"<!doctype html><title>signed carry</title>ok" + seen)
    def log_message(self, *args):
        pass
server = http.server.ThreadingHTTPServer(("127.0.0.1", 0), Page)
print(server.server_port, flush=True)
server.serve_forever()
PY
server=$!
for _ in $(seq 1 50); do [ -s "$work/server.port" ] && break; sleep 0.1; done
port="$(head -1 "$work/server.port")"
[ -n "$port" ] || { echo "error: the local server didn't start" >&2; exit 1; }

run_until_seen() {
  local app="$1" path="$2" pid="" deadline
  open -n -g -a "$app" --env HOME="$work/home" --env CFFIXED_USER_HOME="$work/home" --env ARDIA_BACKGROUND=1 \
    "http://127.0.0.1:$port$path"
  deadline=$((SECONDS + 120))
  until grep -q "^/seen$path " "$work/www/requests.log" 2>/dev/null || [ $SECONDS -ge $deadline ]; do sleep 1; done
  pid="$(pgrep -f "^$app/Contents/MacOS/" | head -1 || true)"
  if [ -n "$pid" ]; then
    "$work/quit" "$pid" >/dev/null 2>&1 || true
    for _ in $(seq 1 60); do kill -0 "$pid" 2>/dev/null || break; sleep 0.5; done
    kill -0 "$pid" 2>/dev/null && kill -KILL "$pid" 2>/dev/null || true
  fi
  grep "^$path " "$work/www/requests.log" 2>/dev/null | tail -1
}
first="$(run_until_seen "$work/react-native/Ardia.app" /set)"
check "the React Native app, signed, loaded the page that sets the cookie" "$([ -n "$first" ] && echo 1 || echo 0)" "$first"
security find-generic-password -s "Ardia Safe Storage" -a "Ardia" "$keychain" >/dev/null 2>&1 && ok=1 || ok=0
check "it created the Ardia Safe Storage item in the default keychain" $ok
data="$work/home/Library/Application Support/$test_id"
cookies="$(sqlite3 -readonly "file:$data/Chromium/Default/Cookies?immutable=1" "select hex(substr(encrypted_value,1,3)) from cookies where name = 'signed_carry'" 2>/dev/null || true)"
check "the cookie is stored encrypted with the Safe Storage key (v10)" "$([ "$cookies" = 763130 ] && echo 1 || echo 0)" "${cookies:-no row}"
second="$(run_until_seen "$work/gpui/Ardia.app" /check)"
[[ "$second" == *"signed_carry=yes"* ]] && ok=1 || ok=0
check "the GPUI app, signed like it, decrypted the cookie with the same keychain item and sent it" $ok "${second:-no request}"
[ -f "$data/gpui-adopted.json" ] && ok=1 || ok=0
check "the GPUI app kept its backup of the React Native documents first" $ok
exit $status
