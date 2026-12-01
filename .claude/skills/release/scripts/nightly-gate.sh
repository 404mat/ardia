#!/usr/bin/env bash
# The nightly's quick perf gate on the bench Mac: CI's dry-run candidate against the previous published nightly.
#
#   .claude/skills/release/scripts/nightly-gate.sh <version> <dry-run id> [--host mini] [--previous <version>] [--fresh]
#   .claude/skills/release/scripts/nightly-gate.sh <version> --dmg <Ardia-<version>.dmg> [--host mini] [--fresh]
#
# Downloads the dry run's release artifact (gh), copies its DMG and this checkout's perf tooling to <host>
# (~/ardia-scratch/nightly-gate/<version>/<candidate-id>), runs apps/browser/scripts/perf/quick-gate.sh there detached under the
# perflab lock, waits for it (NIGHTLY_GATE_DEADLINE seconds, default 2400), prints the verdict table and exits with the
# gate's status: 0 pass, 1 a row fails (don't publish; report the rows), 2 invalid (rerun), 75 the lock stayed busy,
# 76 the deadline passed (the gate keeps running there; rerun this to read it). Copies the verdict to
# dist/<version>-gate/verdict.md. Reuses a finished pass/fail verdict only when the candidate DMG and control match;
# invalid/errored runs and --fresh start a new attempt.
set -uo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
usage() { sed -n '2,/^set /p' "$0" | sed '$d; s/^# \{0,1\}//'; exit "${1:-64}"; }
version="" run="" dmg="" host=mini previous="" fresh=0
while [ $# -gt 0 ]; do
  case "$1" in
    -h | --help) usage 0 ;;
    --host) host="${2:?}"; shift 2 ;;
    --dmg) dmg="${2:?}"; shift 2 ;;
    --previous) previous="${2:?}"; shift 2 ;;
    --fresh) fresh=1; shift ;;
    -*) usage ;;
    *) if [ -z "$version" ]; then version="$1"; elif [ -z "$run" ]; then run="$1"; else usage; fi; shift ;;
  esac
done
[ -n "$version" ] && { [ -n "$run" ] || [ -n "$dmg" ]; } || usage
local_dir="$root/dist/$version-gate"
mkdir -p "$local_dir"
if [ -z "$dmg" ]; then
  gh run download "$run" -R ardia-browser/ardia -n release -D "$local_dir/artifact" || { echo "nightly-gate: couldn't download run $run's release artifact" >&2; exit 10; }
  shopt -s nullglob
  dmgs=("$local_dir"/artifact/Ardia-*.dmg)
  shopt -u nullglob
  dmg="${dmgs[0]:-}"
fi
[ -s "$dmg" ] || { echo "nightly-gate: no DMG to gate" >&2; exit 10; }
dmg_sha="$(shasum -a 256 "$dmg" | awk '{ print $1 }')"
prev_id="${previous:-auto}"
prev_id="${prev_id//[^A-Za-z0-9._-]/_}"
remote="ardia-scratch/nightly-gate/$version/${dmg_sha:0:12}-$prev_id"
token="$$-$(date +%s)"
claimed=0
cleanup_claim() {
  if [ "$claimed" = 1 ]; then
    ssh "$host" bash -s -- "$remote" "$token" <<'EOF' >/dev/null 2>&1 || true
dir="$HOME/$1"
token="$2"
if [ -f "$dir/active.lock/owner" ] && [ "$(cat "$dir/active.lock/owner" 2>/dev/null || true)" = "$token" ]; then
  rm -rf "$dir/active.lock"
fi
EOF
  fi
}
trap cleanup_claim EXIT
action="$(ssh "$host" bash -s -- "$remote" "$fresh" "$token" <<'EOF'
set -euo pipefail
dir="$HOME/$1"
fresh="$2"
token="$3"
mkdir -p "$dir"
if [ ! -d "$dir/active.lock" ] && [ "$fresh" = 0 ] && [ -f "$dir/status" ]; then
  saved="$(cat "$dir/status" 2>/dev/null || true)"
  if [ "$saved" = 0 ] || [ "$saved" = 1 ]; then
    printf 'reuse:%s\n' "$saved"
    exit 0
  fi
fi
if mkdir "$dir/active.lock" 2>/dev/null; then
  printf '%s\n' "$token" > "$dir/active.lock/owner"
  mkdir -p "$dir/repo"
  rm -f "$dir/status" "$dir/status.tmp" "$dir/gate.log"
  if [ ! -d "$dir/repo/.git" ]; then git -C "$dir/repo" init -q; fi
  touch "$HOME/ardia-scratch/nightly-gate/.metadata_never_index"
  printf 'claimed\n'
  exit 0
fi
if [ -f "$dir/active.lock/runner.pid" ]; then
  rpid="$(cat "$dir/active.lock/runner.pid" 2>/dev/null || true)"
  if [ -n "$rpid" ] && ! kill -0 "$rpid" 2>/dev/null; then
    if mkdir "$dir/reclaim.lock" 2>/dev/null; then
      if [ -f "$dir/active.lock/runner.pid" ] && [ "$(cat "$dir/active.lock/runner.pid" 2>/dev/null || true)" = "$rpid" ] && ! kill -0 "$rpid" 2>/dev/null; then
        rm -rf "$dir/active.lock"
        mkdir "$dir/active.lock"
        printf '%s\n' "$token" > "$dir/active.lock/owner"
        mkdir -p "$dir/repo"
        rm -f "$dir/status" "$dir/status.tmp" "$dir/gate.log"
        if [ ! -d "$dir/repo/.git" ]; then git -C "$dir/repo" init -q; fi
        touch "$HOME/ardia-scratch/nightly-gate/.metadata_never_index"
        rmdir "$dir/reclaim.lock" 2>/dev/null || true
        printf 'claimed\n'
        exit 0
      fi
      rmdir "$dir/reclaim.lock" 2>/dev/null || true
    fi
  fi
fi
printf 'busy\n'
EOF
)" || exit 10
case "$action" in
  reuse:0 | reuse:1)
    ssh "$host" bash -s -- "$remote" <<'EOF' | grep -v '^\[bench' | tee "$local_dir/verdict.md"
cat "$HOME/$1/gate.log"
EOF
    exit "${action#reuse:}"
    ;;
  busy)
    if [ "$fresh" = 1 ]; then
      echo "nightly-gate: another gate for $version is still running on $host; wait for it to finish before starting a fresh attempt" >&2
      exit 75
    fi
    echo "nightly-gate: a gate for $version is already running on $host; reading it"
    ;;
  claimed)
    claimed=1
    (cd "$root" && rsync -a --no-times --checksum -R apps/browser/scripts/perf scripts/lib scripts/agent package.json "$host:$remote/repo/") || exit 10
    rsync -a "$dmg" "$host:$remote/candidate.dmg" || exit 10
    ssh "$host" bash -s -- "$remote" "$previous" <<'EOF' || exit 10
set -euo pipefail
dir="$HOME/$1"
previous="$2"
cd "$dir"
nohup zsh -lc '
  dir="$1"
  previous="$2"
  trap '\''rm -rf "$dir/active.lock"'\'' EXIT
  printf "%s\n" "$$" > "$dir/active.lock/runner.pid"
  args=("$dir/candidate.dmg" --out "$dir/gate")
  if [ -n "$previous" ]; then args+=(--previous "$previous"); fi
  "$dir/repo/apps/browser/scripts/perf/quick-gate.sh" "${args[@]}"
  rc=$?
  printf "%s\n" "$rc" > "$dir/status.tmp"
  mv "$dir/status.tmp" "$dir/status"
' _ "$dir" "$previous" > "$dir/gate.log" 2>&1 < /dev/null &
EOF
    claimed=0
    ;;
  *)
    echo "nightly-gate: unexpected claim result on $host: $action" >&2
    exit 10
    ;;
esac
echo "nightly-gate: running on $host (~/$remote/gate.log)"
deadline=$(( $(date +%s) + ${NIGHTLY_GATE_DEADLINE:-2400} ))
status=""
while [ "$(date +%s)" -lt "$deadline" ]; do
  status="$(ssh "$host" bash -s -- "$remote" <<'EOF' 2>/dev/null || true
cat "$HOME/$1/status" 2>/dev/null || true
EOF
)"
  [ -n "$status" ] && break
  sleep 30
done
ssh "$host" bash -s -- "$remote" <<'EOF' | grep -v '^\[bench' | tee "$local_dir/verdict.md"
cat "$HOME/$1/gate.log" 2>/dev/null || true
EOF
[ -n "$status" ] || { echo "nightly-gate: still running after the deadline; rerun this to read it" >&2; exit 76; }
exit "$status"
