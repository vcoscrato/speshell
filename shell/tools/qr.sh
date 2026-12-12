#!/usr/bin/env bash
# Copies what a QR code or barcode in a selected area says, and reports its result on stdout.
set -euo pipefail
# shellcheck source=lib.sh
source "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/lib.sh"

region="$(select_region)"
[[ -n "$region" ]] || exit 0

text="$(grim -g "$region" -t png - | zbarimg -q --raw -1 - 2>/dev/null || true)"
if [[ -z "$text" ]]; then
  printf 'empty\n'
  exit 0
fi
printf '%s' "$text" | wl-copy >/dev/null 2>&1
printf 'ok\n%s' "$text"
