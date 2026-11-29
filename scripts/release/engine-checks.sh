chromium_version_of() {
  local framework="$1" version
  version="$(plutil -extract CFBundleShortVersionString raw "$framework/Versions/Current/Resources/Info.plist" 2>/dev/null)" \
    || { echo "error: can't read the Chromium version of $framework" >&2; return 1; }
  [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+\.[0-9]+$ ]] \
    || { echo "error: the framework at $framework says it is Chromium '$version', which isn't a Chromium version" >&2; return 1; }
  printf '%s\n' "$version"
}

port_chromium_matches() {
  local tree="$1" version="$2" named
  named="$(sed -n 's/^export CHROMIUM_VERSION=//p' "$tree/engine/patches/build/env.sh" 2>/dev/null | head -1)"
  [ "$named" = "$version" ] \
    || { echo "error: the framework is Chromium $version, but the port's engine/patches/build/env.sh names ${named:-nothing}" >&2; return 1; }
}

provenance_line() {
  sed -n "s/^$2 \\([0-9a-f]\\{40\\}\\)\$/\\1/p" "$1" 2>/dev/null | head -1
}

port_build_matches() {
  local tree="$1" provenance="$2" candidate="$3" head recorded key port_key
  head="$(git -C "$tree" rev-parse HEAD)" || { echo "error: $tree isn't a git checkout of the port" >&2; return 1; }
  recorded="$(provenance_line "$provenance" "gpui port")"
  [ "$recorded" = "$head" ] || { [ "$candidate" = 1 ] && [ -z "$recorded" ]; } \
    || { echo "error: the build names port ${recorded:-nothing} in provenance.txt, but the port checkout $tree is $head" >&2; return 1; }
  key="$(provenance_line "$provenance" "engine key")"
  port_key="$("$tree/engine/engine-key.sh" --platform macos)" || { echo "error: the port's engine/engine-key.sh failed" >&2; return 1; }
  [ "$key" = "$port_key" ] \
    || { echo "error: the build's provenance.txt names engine key ${key:-nothing}, but its port commit's engine key is $port_key" >&2; return 1; }
}
