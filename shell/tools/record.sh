#!/usr/bin/env bash
# Usage: record.sh [region|screen|stop|status]
# Records a selected region (default) or the focused output with audio to
# Videos/Recordings. Prints "started\tPID\tFILE" once wf-recorder is running, then
# "ok\nFILE" or "err\nMESSAGE" once it finishes.
set -euo pipefail
# shellcheck source=lib.sh
source "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/lib.sh"

mode="${1:-region}"
case "$mode" in
  region|screen|stop|status) ;;
  *)
    printf 'usage: record.sh [region|screen|stop|status]\n' >&2
    exit 2
    ;;
esac

pid_file="$runtime_dir/record.pid"
file_file="$runtime_dir/record.file"
pid="$(cat -- "$pid_file" 2>/dev/null || true)"
if [[ ! "$pid" =~ ^[0-9]+$ || "$(cat -- "/proc/$pid/comm" 2>/dev/null || true)" != wf-recorder ]]; then
  pid=""
fi

if [[ "$mode" == status ]]; then
  if [[ -n "$pid" ]]; then
    ps -o etimes= -p "$pid" 2>/dev/null | tr -d ' ' || true
  fi
  exit 0
fi
# SIGINT lets wf-recorder finalize the MP4 container cleanly.
if [[ -n "$pid" ]] && kill -INT "$pid" 2>/dev/null; then
  exit 0
fi
[[ "$mode" != stop ]] || exit 0

exec {lock}>"$runtime_dir/record.lock"
flock -n "$lock" || exit 0

case "$mode" in
  region)
    region="$(select_region)"
    [[ -n "$region" ]] || exit 0
    target=(-g "$region")
    ;;
  screen)
    output="$(focused_output)"
    if [[ -n "$output" ]]; then
      target=(-o "$output")
    else
      target=()
    fi
    ;;
esac

file="$(timestamped_file VIDEOS Recordings Recording).mp4"
log="$runtime_dir/record.log"
wf-recorder "${target[@]}" --audio -f "$file" {lock}>&- >"$log" 2>&1 </dev/null &
pid=$!
printf '%s\n' "$pid" >"$pid_file"
printf '%s\n' "$file" >"$file_file"
printf 'started\t%s\t%s\n' "$pid" "$file" 2>/dev/null || true

status=0
wait "$pid" || status=$?
rm -f -- "$pid_file" "$file_file"
exec {lock}>&-

if [[ ! -s "$file" ]]; then
  printf 'err\n%s\n' "$(tail -n1 "$log" 2>/dev/null || true)" 2>/dev/null || true
  exit "$((status > 0 ? status : 1))"
fi
printf 'ok\n%s\n' "$file" 2>/dev/null || true
