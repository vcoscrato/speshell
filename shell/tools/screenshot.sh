#!/usr/bin/env bash
# Usage: screenshot.sh [region|screen]
# Saves a screenshot of a selected region (default) or the focused output to
# Pictures/Screenshots, copies it to the clipboard, and reports its result on stdout.
set -euo pipefail
# shellcheck source=lib.sh
source "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/lib.sh"

case "${1:-region}" in
  region)
    region="$(select_region)"
    [[ -n "$region" ]] || exit 0
    capture=(grim -g "$region")
    ;;
  screen)
    output="$(focused_output)"
    if [[ -n "$output" ]]; then
      capture=(grim -o "$output")
    else
      capture=(grim)
    fi
    ;;
  *)
    printf 'usage: screenshot.sh [region|screen]\n' >&2
    exit 2
    ;;
esac

file="$(timestamped_file PICTURES Screenshots Screenshot).png"
if ! "${capture[@]}" "$file" 2>/dev/null; then
  printf 'err\n%s\n' "Couldn't capture the screen."
  exit 1
fi
wl-copy --type image/png <"$file" >/dev/null 2>&1
printf 'ok\n%s\n' "$file"
