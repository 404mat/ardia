keychain_paths() { sed -E 's/^[[:space:]]*"(.*)"[[:space:]]*$/\1/'; }

save_keychains() {
  local file="$1" default line
  default="$(security default-keychain -d user | keychain_paths)"
  {
    printf '%s\n' "$default"
    security list-keychains -d user | keychain_paths | while IFS= read -r line; do
      [ -n "$line" ] && printf '%s\n' "$line"
    done
  } > "$file"
}

prepend_keychain() {
  local keychain="$1" line
  local -a list=("$keychain")
  while IFS= read -r line; do
    [ -n "$line" ] && [ "$line" != "$keychain" ] && list+=("$line")
  done < <(security list-keychains -d user | keychain_paths)
  security list-keychains -d user -s "${list[@]}"
  [ "$(security list-keychains -d user | keychain_paths | head -1)" = "$keychain" ] \
    || { echo "error: $keychain isn't first in the keychain search list" >&2; return 1; }
}

isolate_keychain() {
  local keychain="$1" searched
  security list-keychains -d user -s "$keychain"
  security default-keychain -d user -s "$keychain"
  searched="$(security list-keychains -d user | keychain_paths)"
  [ "$searched" = "$keychain" ] || { echo "error: the search list isn't the test keychain alone: $searched" >&2; return 1; }
}

restore_keychains() {
  local file="$1" default now wanted
  local -a list=()
  [ -f "$file" ] || return 0
  default="$(head -1 "$file")"
  while IFS= read -r line; do
    [ -n "$line" ] && list+=("$line")
  done < <(tail -n +2 "$file")
  if [ ${#list[@]} -gt 0 ]; then security list-keychains -d user -s "${list[@]}"; fi
  [ -z "$default" ] || security default-keychain -d user -s "$default"
  now="$(security list-keychains -d user | keychain_paths)"
  wanted="$(printf '%s\n' "${list[@]}")"
  [ "$now" = "$wanted" ] || { echo "error: the keychain search list wasn't restored: $now" >&2; return 1; }
  [ -z "$default" ] || [ "$(security default-keychain -d user | keychain_paths)" = "$default" ] \
    || { echo "error: the default keychain wasn't restored" >&2; return 1; }
}
