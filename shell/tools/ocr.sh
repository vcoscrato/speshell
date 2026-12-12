#!/usr/bin/env bash
# Copies the text in a selected area, read with Tesseract in SPESHELL_OCR_LANGUAGES,
# and reports its result on stdout.
set -euo pipefail
# shellcheck source=lib.sh
source "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/lib.sh"

region="$(select_region)"
[[ -n "$region" ]] || exit 0

languages="${SPESHELL_OCR_LANGUAGES:-eng}"
error_file="$runtime_dir/ocr.log"
if ! text="$({ grim -g "$region" -t png - | tesseract stdin stdout -l "$languages" --psm 6; } 2>"$error_file")"; then
  msg="$(grep -m1 -i 'error\|failed' "$error_file" || tail -n1 "$error_file" || true)"
  printf 'err\n%s\n' "$msg"
  exit 1
fi
text="$(printf '%s' "$text" | tr -d '\f')"

if [[ -z "$text" ]]; then
  printf 'empty\n'
  exit 0
fi
printf '%s' "$text" | wl-copy >/dev/null 2>&1
printf 'ok\n%s' "$text"
