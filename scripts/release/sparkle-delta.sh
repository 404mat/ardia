#!/usr/bin/env bash
set -euo pipefail

usage="usage: SPARKLE_BIN=<dir> [APPCAST_CROSS_APP_DELTAS=build|skip] scripts/release/sparkle-delta.sh <work dir> <new app> <zip bytes> <earlier build>
  Builds the Sparkle delta from <work dir>/<earlier build>.zip to <new app> as generate_appcast would (the delta format
  the earlier app's Sparkle reads, default compression), applies it to a scratch copy to prove it rebuilds the new app,
  and writes <work dir>/<earlier build>.result: built <delta name> <bytes>, skipped <reason> or failed <reason>.
  APPCAST_CROSS_APP_DELTAS=skip skips an earlier build that is the other Mac app (React Native or GPUI, read from the
  bundle's ArdiaMacApp key). Prints a line as it starts and one as it ends."
work="${1:?$usage}"
new_app="${2:?$usage}"
zip_bytes="${3:?$usage}"
from="${4:?$usage}"
sparkle="${SPARKLE_BIN:?$usage}"
cross_app="${APPCAST_CROSS_APP_DELTAS:-build}"
result="$work/$from.result"
base_zip="$work/$from.zip"
tree="$work/$from.tree"
started=$SECONDS

finish() {
  printf '%s\n' "$*" > "$result.part"
  mv "$result.part" "$result"
  rm -rf "$tree"
  exit 0
}
took() {
  local seconds=$((SECONDS - started))
  printf '%dm%02ds' $((seconds / 60)) $((seconds % 60))
}
app_kind() {
  [ "$(plutil -extract ArdiaMacApp raw "$1/Contents/Info.plist" 2>/dev/null || true)" = gpui ] && echo gpui || echo react-native
}
delta_format() {
  local framework
  framework="$(plutil -extract CFBundleVersion raw "$1/Contents/Frameworks/Sparkle.framework/Resources/Info.plist" 2>/dev/null || true)"
  case "$framework" in
    '' | *[!0-9]*) echo "" ;;
    *) if [ "$framework" -ge 2041 ]; then echo 4; elif [ "$framework" -ge 2010 ]; then echo 3; else echo 2; fi ;;
  esac
}
only_app() {
  local found=() entry
  for entry in "$1"/*.app; do [ -d "$entry" ] && found+=("$entry"); done
  [ "${#found[@]}" = 1 ] && echo "${found[0]}"
}

[[ "$from" =~ ^[0-9]+$ ]] || { echo "error: the earlier build is a build number, got '$from'" >&2; exit 2; }
[[ "$zip_bytes" =~ ^[1-9][0-9]*$ ]] || { echo "error: zip bytes is a positive whole number, got '$zip_bytes'" >&2; exit 2; }
case "$cross_app" in build | skip) ;; *) echo "error: APPCAST_CROSS_APP_DELTAS is build or skip, got '$cross_app'" >&2; exit 2 ;; esac
rm -f "$result"
[ -f "$base_zip" ] || finish "failed no zip for build $from"
rm -rf "$tree"
mkdir -p "$tree"
ditto -x -k "$base_zip" "$tree" 2>/dev/null || finish "failed build $from's zip doesn't unpack"
old_app="$(only_app "$tree")" || finish "failed build $from's zip doesn't hold exactly one app"
old_kind="$(app_kind "$old_app")"
new_kind="$(app_kind "$new_app")"
if [ "$old_kind" != "$new_kind" ]; then
  [ "$cross_app" = build ] || finish "skipped build $from is the $old_kind app and this release the $new_kind app (APPCAST_CROSS_APP_DELTAS=skip)"
  kinds=" ($old_kind → $new_kind)"
else
  kinds=""
fi
new_name="$(basename "$new_app" .app)"
new_build="$(plutil -extract CFBundleVersion raw "$new_app/Contents/Info.plist" 2>/dev/null)" || finish "failed the new app has no CFBundleVersion"
delta_name="$new_name$new_build-$from.delta"
delta="$work/$delta_name"
format="$(delta_format "$old_app")"
format_args=()
[ -z "$format" ] || format_args=(--version "$format")
echo "    delta from build $from$kinds: started${format:+, Sparkle delta format $format}"
rm -f "$delta"
if ! "$sparkle/BinaryDelta" create ${format_args[@]+"${format_args[@]}"} "$old_app" "$new_app" "$delta" >"$work/$from.log" 2>&1; then
  rm -f "$delta"
  finish "failed BinaryDelta create exited non-zero after $(took) ($(tail -c 300 "$work/$from.log" | tr '\n' ' '))"
fi
applied="$tree/applied.app"
if ! "$sparkle/BinaryDelta" apply "$old_app" "$applied" "$delta" >>"$work/$from.log" 2>&1; then
  rm -f "$delta"
  finish "failed the delta doesn't apply to build $from ($(tail -c 300 "$work/$from.log" | tr '\n' ' '))"
fi
bytes="$(wc -c < "$delta" | tr -d ' ')"
echo "    delta from build $from$kinds: $((bytes / 1048576)) MB, $((bytes * 100 / zip_bytes))% of the zip, in $(took)"
finish "built $delta_name $bytes"
