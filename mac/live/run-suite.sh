#!/bin/bash
# vietype live typing suite: one command for the phase 2 live test.
#
#   live/run-suite.sh <out-dir> [--quick] [--apps textedit,terminal,safari,chrome,switch] [--tap-args "..."]
#
# Builds this checkout's app (cargo build --release) and the key driver
# (live/drv from live/drv.swift), then runs one session per app. Each session
# takes the live-typing lock (name: $SUITE_NAME, default "suite"), starts the
# tap with a kill timer, runs its cases, stops the tap, closes its window and
# releases the lock. --quick runs a short subset under a single lock.
# `switch` (P2) uses TextEdit and Chrome together: per-app EN/VI memory.
# Writes <out-dir>/results.jsonl and <out-dir>/results.md; exit 0 only if
# every judged case passed.
#
# Env: SUITE_NAME (lock owner), LIVE_LOCK (path to live-lock.sh; default
# ../../live-lock.sh from this folder), SESSION_BUDGET_S (default 660).
set -u

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
PY=/usr/bin/python3
LOCK_SH=${LIVE_LOCK:-$HERE/../../live-lock.sh}
NAME=${SUITE_NAME:-suite}
BUDGET=${SESSION_BUDGET_S:-660}   # per session; the lock is held < 12 min
HARD_S=$((BUDGET + 40))           # watchdog: kill the session after this

usage() { sed -n '2,17p' "$0" | sed 's/^# \{0,1\}//'; exit 2; }

[ $# -ge 1 ] || usage
OUT=$1; shift
case $OUT in -*) usage;; esac
QUICK=""
APPS="textedit,terminal,safari,chrome,switch"
TAP_ARGS="-v"
while [ $# -gt 0 ]; do
  case $1 in
    --quick) QUICK="--quick";;
    --apps) shift; APPS=${1:?--apps needs a list};;
    --tap-args) shift; TAP_ARGS="-v ${1:-}";;
    -h|--help) usage;;
    *) echo "unknown argument: $1" >&2; usage;;
  esac
  shift
done
for a in ${APPS//,/ }; do
  case $a in textedit|terminal|safari|chrome|switch) ;; *) echo "unknown app: $a" >&2; exit 2;; esac
done
# --quick holds one lock for every session: keep each one short.
[ -n "$QUICK" ] && [ -z "${SESSION_BUDGET_S:-}" ] && BUDGET=150 && HARD_S=190
[ -x "$LOCK_SH" ] || { echo "lock script not found: $LOCK_SH" >&2; exit 2; }

mkdir -p "$OUT"
OUT=$(cd "$OUT" && pwd)
rm -f "$OUT/results.jsonl" "$OUT/results.md" "$OUT/errors.txt" "$OUT"/tap-*.log "$OUT"/.state-*.json
T0=$(date +%s)

# ---- build (no lock needed)
echo "== build: $ROOT"
(cd "$ROOT" && RUSTUP_TOOLCHAIN=stable cargo build --release 2>&1 | tail -3) || exit 1
BIN="$ROOT/target/release/vietype"
[ -x "$BIN" ] || { echo "no binary at $BIN" >&2; exit 1; }
if [ ! -x "$HERE/drv" ] || [ "$HERE/drv.swift" -nt "$HERE/drv" ]; then
  echo "== build: live/drv"
  swiftc -O "$HERE/drv.swift" -o "$HERE/drv" || exit 1
fi
COMMIT=$(git -C "$ROOT" rev-parse --short HEAD 2>/dev/null || echo "?")
DIRTY=$(git -C "$ROOT" status --porcelain 2>/dev/null | grep -v '^??' | grep -q . && echo "+local changes" || echo "clean")
BRANCH=$(git -C "$ROOT" rev-parse --abbrev-ref HEAD 2>/dev/null || echo "?")

# ---- lock + cleanup on every exit path
HELD=0
CUR=""
SESSION_PID=""
WATCHDOG=""
SESSION_LOG=""

kill_ours() {
  # Only this checkout's binary: other worktrees' taps are not ours.
  pkill -f "^$BIN " 2>/dev/null
  sleep 0.3
  pkill -9 -f "^$BIN " 2>/dev/null
}

end_session() {
  [ -n "$WATCHDOG" ] && { pkill -P "$WATCHDOG" 2>/dev/null; kill "$WATCHDOG" 2>/dev/null; }
  WATCHDOG=""
  if [ -n "$SESSION_PID" ] && kill -0 "$SESSION_PID" 2>/dev/null; then
    kill -TERM "$SESSION_PID" 2>/dev/null; sleep 2; kill -9 "$SESSION_PID" 2>/dev/null
  fi
  SESSION_PID=""
  for s in $CUR; do "$PY" "$HERE/run.py" cleanup "$s" --out "$OUT"; done
  CUR=""
  kill_ours
  if pgrep -f "^$BIN " >/dev/null; then echo "WARNING: tap still running" >&2; fi
}

release() {
  if [ "$HELD" = 1 ]; then
    end_session
    local left; left=$(pgrep -fl "$BIN" | grep -v -e cargo -e rustc)
    [ -n "$left" ] && echo "note: vietype processes at release: $left"
    "$LOCK_SH" release "$NAME"
    HELD=0
  fi
}

on_exit() { release; }
trap on_exit EXIT
trap 'echo "interrupted" >&2; exit 130' INT TERM HUP

WAITED=0
HELD_TOTAL=0
acquire() {
  local w0; w0=$(date +%s)
  "$LOCK_SH" acquire "$NAME" || { echo "could not take the lock" >&2; exit 1; }
  WAITED=$(( WAITED + $(date +%s) - w0 ))
  HELD=1
  LOCK_T0=$(date +%s)
}

SESS_TIMES=""
run_sessions() {   # run_sessions s1 [s2 ...] under one lock
  acquire
  CUR="$*"
  local s rc
  for s in "$@"; do
    "$PY" "$HERE/run.py" session "$s" --out "$OUT" --bin "$BIN" $QUICK --tap-args "$TAP_ARGS" \
      --budget "$BUDGET" &
    SESSION_PID=$!
    ( sleep "$HARD_S" && { echo "watchdog: session $s over ${HARD_S}s, killing" >&2
      kill -TERM "$SESSION_PID" 2>/dev/null; pkill -f "^$BIN "; } ) 2>/dev/null &
    WATCHDOG=$!
    wait "$SESSION_PID"; rc=$?
    pkill -P "$WATCHDOG" 2>/dev/null; kill "$WATCHDOG" 2>/dev/null; WATCHDOG=""
    SESSION_PID=""
    [ $rc -ne 0 ] && echo "session $s: rc $rc"
  done
  local held=$(( $(date +%s) - LOCK_T0 ))
  SESS_TIMES="$SESS_TIMES $*=${held}s"
  HELD_TOTAL=$(( HELD_TOTAL + held ))
  release
}

list=${APPS//,/ }
if [ -n "$QUICK" ]; then
  run_sessions $list
else
  for s in $list; do run_sessions "$s"; done
fi

RUNTIME=$(( $(date +%s) - T0 ))
"$PY" - "$OUT/meta.json" "$COMMIT" "$BRANCH $DIRTY" "${QUICK:-full} apps=$APPS tap-args=$TAP_ARGS" "$RUNTIME" "$SESS_TIMES" "$WAITED" "$HELD_TOTAL" <<'EOF'
import json, sys
p, commit, tree, opts, rt, st, waited, held = sys.argv[1:]
json.dump(dict(commit=commit, tree=tree, options=opts, runtime_s=float(rt), sessions=st.strip(),
               lock_wait_s=float(waited), lock_held_s=float(held)), open(p, "w"))
EOF
"$PY" "$HERE/run.py" report --out "$OUT"
rc=$?
echo "runtime: ${RUNTIME}s (waiting for the lock ${WAITED}s, holding it ${HELD_TOTAL}s); lock per session:$SESS_TIMES"
exit $rc
