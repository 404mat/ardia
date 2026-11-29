#!/usr/bin/env bash
set -euo pipefail

usage="usage: gpui-smoke.sh <dist> <version> [<previous app>]
  Checks a GPUI nightly in <dist> (Ardia-<version>.zip and appcast.xml, as the sign job leaves them) against the
  React Native app it replaces: the previous app is the newest published build before <version> (its zip, checked
  against the appcast's EdDSA signature), unless one is given.
  - the zip holds the GPUI app as com.ardia.browser, with the previous app's feed, update key and team;
  - update-test.sh: the previous app's own Sparkle updates a copy of it to the GPUI app on the nightly channel,
    and a copy on the stable channel isn't offered it;
  - carryover.sh --gpui: data the previous app made (two profiles, tabs, cookies, localStorage, passwords,
    bookmarks, history, an address, site settings, an extension, uBO settings, app settings) opens in the GPUI app
    started without ARDIA_DATA_DIR, which keeps a copy of the documents first; then the previous app reads it all back.
  Test copies only, in a fake home; never the real data or /Applications/Ardia.app."
dist="${1:?$usage}"
version="${2:?$usage}"
previous_app="${3:-}"
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
. "$root/scripts/lib/releases.sh"
work="$(cd "$(mktemp -d "${TMPDIR:-/tmp}/ac-gpui-smoke.XXXXXX")" && pwd -P)"
trap 'rm -rf "$work"' EXIT
status=0
check() { if [ "$2" = 1 ]; then echo "PASS  $1${3:+  ($3)}"; else echo "FAIL  $1${3:+  ($3)}"; status=1; fi; }
info() { /usr/libexec/PlistBuddy -c "Print :$2" "$1/Contents/Info.plist" 2>/dev/null || true; }
die() { echo "error: $*" >&2; exit 1; }

zip="$dist/Ardia-$version.zip"
feed="$dist/appcast.xml"
[ -f "$zip" ] && [ -f "$feed" ] || die "no $zip or $feed"
mkdir -p "$work/new" && ditto -x -k "$zip" "$work/new"
new="$(ls -d "$work/new"/*.app | head -1)"
[ -d "$new" ] || die "$zip holds no app"
[ "$(info "$new" ArdiaMacApp)" = gpui ] && ok=1 || ok=0
check "the zip holds the GPUI app" $ok "$(basename "$new"), $(info "$new" CFBundleIdentifier) $(info "$new" CFBundleShortVersionString) build $(info "$new" CFBundleVersion)"

swiftc -O "$here/ed25519.swift" -o "$work/ed25519" 2>/dev/null
published_app() {
  local as="$1" pick="$2" build url length signature
  read -r build url length signature < <(appcast delta-bases "$work/published.xml" "$pick" 1) \
    || die "the published appcast has no build to compare with ($pick)"
  curl -fsSL --retry 3 -o "$work/$as.zip" "$url" || die "couldn't download $url"
  [ "$(stat -f %z "$work/$as.zip")" = "$length" ] && "$work/ed25519" verify "$work/$as.zip" "$signature" "$(info "$new" SUPublicEDKey)" >/dev/null 2>&1 \
    || die "build $build's zip doesn't match the appcast's length and EdDSA signature"
  mkdir -p "$work/$as" && ditto -x -k "$work/$as.zip" "$work/$as"
  ls -d "$work/$as"/*.app | head -1
}
update_from="$previous_app"
if [ -z "$previous_app" ]; then
  curl -fsSL --retry 3 -o "$work/published.xml" "$LATEST_DOWNLOAD_URL/appcast.xml" || die "couldn't fetch the published appcast"
  update_from="$(published_app newest "$version")"
  previous_app="$update_from"
  if [ -n "$(info "$update_from" ArdiaMacApp)" ]; then
    echo "      the newest build, $(info "$update_from" CFBundleShortVersionString), is a GPUI nightly: the newest stable is the React Native app to carry data from"
    previous_app="$(published_app stable 0.0.0)"
  fi
fi
[ -d "$previous_app" ] || die "no previous app at $previous_app"
from="$(info "$previous_app" CFBundleShortVersionString)"
[ -z "$(info "$previous_app" ArdiaMacApp)" ] && ok=1 || ok=0
check "the previous build is the React Native app" $ok "$from build $(info "$previous_app" CFBundleVersion)"

same=1
for key in CFBundleIdentifier SUFeedURL SUPublicEDKey; do
  [ "$(info "$new" $key)" = "$(info "$previous_app" $key)" ] || { same=0; echo "      $key: $(info "$previous_app" $key) → $(info "$new" $key)"; }
done
check "same bundle id, feed and update key as $from" $same
old_dr="$(codesign -d -r- "$previous_app" 2>&1 | sed -n 's/^designated => //p')"
codesign --verify -R="$old_dr" "$new" 2>"$work/dr.log" && ok=1 || ok=0
check "satisfies $from's designated requirement (Sparkle, the keychain and TCC trust it)" $ok "$(head -c 160 "$work/dr.log")"
[ "$(info "$new" CFBundleVersion)" -gt "$(info "$previous_app" CFBundleVersion)" ] && ok=1 || ok=0
check "build number above $from's" $ok
[ "$(appcast channel "$feed" "$version")" = nightly ] && ok=1 || ok=0
check "the appcast item is on the nightly channel" $ok

TMPDIR="$work" "$here/update-test.sh" "$update_from" "$new" "$feed" "$version" || status=1
TMPDIR="$work" "$here/carryover.sh" "$previous_app" "$new" --gpui || status=1
exit $status
