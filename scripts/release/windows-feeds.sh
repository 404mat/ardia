windows_feed_field() {
  python3 -I -c 'import json, sys; data = open(sys.argv[1], "rb").read(); magic = b"ardia-windows-update 1\n"; assert data.startswith(magic) and len(data) > len(magic) + 64; print(json.loads(data[len(magic) + 64:])[sys.argv[2]])' "$1" "$2" 2>/dev/null
}

windows_live_build() {
  [ -f "$live_windows/$1" ] || { echo 0; return; }
  windows_feed_field "$live_windows/$1" build || die "$stable_tag's $1 isn't a signed Windows update envelope"
}

windows_check_later() {
  windows_check_tags+=("$1")
  windows_check_files+=("$2")
  windows_check_sources+=("$3")
}

plan_windows_feeds() {
  windows_nightly_feed=()
  windows_check_tags=()
  windows_check_files=()
  windows_check_sources=()
  live_windows="$work/live-windows"
  mkdir -p "$live_windows"
  local live_assets name live_build
  if [ "${live_feed_listed_tag:-}" = "$stable_tag" ]; then
    live_assets="$live_feed_listed_names"
  else
    live_assets="$(gh release view "$stable_tag" -R "$REPO" --json assets -q '.assets[].name')" \
      || die "couldn't list $stable_tag's assets, so the live Windows feeds can't be compared"
    live_feed_listed_tag="$stable_tag"
    live_feed_listed_names="$live_assets"
  fi
  for name in windows-update-stable.feed windows-update-nightly.feed; do
    grep -qx "$name" <<<"$live_assets" || continue
    gh release download "$stable_tag" -R "$REPO" -p "$name" -D "$live_windows" --clobber \
      || die "$stable_tag lists $name but it wouldn't download: replacing it blind could move installed Windows apps to an older build"
    windows_live_build "$name" >/dev/null
  done
  if [ "$channel" = stable ]; then
    for name in windows-update-stable.feed windows-update-nightly.feed; do
      live_build="$(windows_live_build "$name")"
      if [ -n "$windows_feed_build" ] && { [ "$name" = windows-update-stable.feed ] || [ "$live_build" -le "$windows_feed_build" ]; }; then
        cp "$windows/windows-update.feed" "$work/$name"
        windows_check_later "v$version" "$work/$name" "$windows/windows-update.feed"
      elif [ "$live_build" -gt 0 ]; then
        cp "$live_windows/$name" "$work/$name"
        windows_check_later "v$version" "$work/$name" "$stable_tag"
        echo "note: the live $name (build $live_build) carries over to $version"
      else
        continue
      fi
      assets+=("$work/$name")
      echo "PASS  $name joins the release"
    done
  elif [ -n "$windows_feed_build" ]; then
    live_build="$(windows_live_build windows-update-nightly.feed)"
    if [ "$live_build" -ge "$windows_feed_build" ]; then
      echo "note: the live Windows nightly feed (build $live_build) is at or past $version (build $windows_feed_build), so it stays"
    else
      cp "$windows/windows-update.feed" "$work/windows-update-nightly.feed"
      windows_nightly_feed=("$work/windows-update-nightly.feed")
      windows_check_later "$stable_tag" "$work/windows-update-nightly.feed" "$windows/windows-update.feed"
    fi
  fi
}

windows_feed_restore_command() {
  local tag="$1" name="$2" source="$3" kept
  kept="${TMPDIR:-/tmp}"
  kept="${kept%/}/$name"
  if [ -f "$source" ]; then
    printf 'cp %q %q && gh release upload %q -R %q --clobber %q' "$source" "$kept" "$tag" "$REPO" "$kept"
  else
    printf 'gh release download %q -R %q -p %q -O %q --clobber && gh release upload %q -R %q --clobber %q' \
      "$source" "$REPO" "$name" "$kept" "$tag" "$REPO" "$kept"
  fi
}

check_windows_feeds() {
  windows_feeds_live=1
  local live_feed="$work/live-feed" index tag file name
  for index in ${windows_check_tags[@]+"${!windows_check_tags[@]}"}; do
    tag="${windows_check_tags[$index]}"
    file="${windows_check_files[$index]}"
    name="$(basename "$file")"
    mkdir -p "$live_feed"
    if gh release download "$tag" -R "$REPO" -p "$name" -D "$live_feed" --clobber \
      && cmp -s "$file" "$live_feed/$name"; then
      echo "PASS  $tag serves the $name just published"
    else
      echo "FAIL  $tag serves the $name just published (put it back: $(windows_feed_restore_command "$tag" "$name" "${windows_check_sources[$index]}"))"
      windows_feeds_live=0
    fi
  done
}
