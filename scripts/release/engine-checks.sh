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
  named="$(sed -n 's/^export CHROMIUM_VERSION=//p' "$tree/engine/patches/build/env.sh" 2>/dev/null | awk 'NR == 1')"
  [ "$named" = "$version" ] \
    || { echo "error: the framework is Chromium $version, but the port's engine/patches/build/env.sh names ${named:-nothing}" >&2; return 1; }
}

committed_chromium_matches() {
  local repo="$1" sha="$2" version="$3" named
  named="$(git -C "$repo" show "$sha:engine/patches/build/env.sh" 2>/dev/null | sed -n 's/^export CHROMIUM_VERSION=//p' | awk 'NR == 1')"
  [ "$named" = "$version" ] \
    || { echo "error: the framework is Chromium $version, but engine/patches/build/env.sh at the port commit $sha names ${named:-nothing}" >&2; return 1; }
}

provenance_line() {
  sed -n "s/^$2 \\([0-9a-f]\\{40\\}\\)\$/\\1/p" "$1" 2>/dev/null | awk 'NR == 1'
}

port_build_matches() {
  local repo="$1" sha="$2" provenance="$3" candidate="$4" recorded key port_key
  [[ "$sha" =~ ^[0-9a-f]{40}$ ]] || { echo "error: the port commit is '$sha', not a full commit SHA" >&2; return 1; }
  git -C "$repo" cat-file -e "$sha^{commit}" 2>/dev/null || { echo "error: $repo doesn't have the port commit $sha: fetch it first" >&2; return 1; }
  recorded="$(provenance_line "$provenance" "gpui port")"
  [ "$recorded" = "$sha" ] || { [ "$candidate" = 1 ] && [ -z "$recorded" ]; } \
    || { echo "error: the build names port ${recorded:-nothing} in provenance.txt, not the $sha preflight pinned" >&2; return 1; }
  key="$(provenance_line "$provenance" "engine key")"
  port_key="$("$repo/engine/engine-key.sh" --platform macos "$sha")" || { echo "error: couldn't key the port commit $sha" >&2; return 1; }
  [ "$key" = "$port_key" ] \
    || { echo "error: the build's provenance.txt names engine key ${key:-nothing}, but its port commit's engine key is $port_key" >&2; return 1; }
}

framework_is_published_engine() {
  local framework="$1" archive="$2" expected_sha="$3" found work status=0
  found="$(shasum -a 256 "$archive" | awk '{ print $1 }')"
  [ -n "$expected_sha" ] && [ "$found" = "$expected_sha" ] \
    || { echo "error: the engine archive's sha256 is $found, not the ${expected_sha:-missing} its table row pins" >&2; return 1; }
  work="$(mktemp -d "${TMPDIR:-/tmp}/ac-engine-check.XXXXXX")"
  if ! tar -xJf "$archive" -C "$work" 2>/dev/null; then
    echo "error: the engine archive doesn't unpack" >&2
    status=1
  elif [ ! -f "$work/Chromium Framework.framework/Versions/Current/Chromium Framework" ] || [ ! -f "$framework/Versions/Current/Chromium Framework" ]; then
    echo "error: no Chromium Framework binary to compare in the archive or in $framework" >&2
    status=1
  else
    local digest published built
    digest="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/macho-code-digest.py"
    published="$(python3 -I "$digest" --tree "$work/Chromium Framework.framework")" || status=1
    built="$(python3 -I "$digest" --tree "$framework")" || status=1
    if [ "$status" = 0 ] && [ -n "$published" ] && [ "$published" != "$built" ]; then
      echo "error: the framework's code isn't the published engine's (signatures aside):" >&2
      diff <(printf '%s\n' "$published") <(printf '%s\n' "$built") | sed -n 's/^[<>] //p' \
        | sed -E 's/ -> .*$//; s/ -?[0-9]+:[0-9]+ [0-9a-f]{64}$//' | sort -u | awk 'NR <= 5' >&2
      status=1
    fi
  fi
  rm -rf "$work"
  return "$status"
}
