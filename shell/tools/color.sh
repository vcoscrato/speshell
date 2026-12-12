#!/usr/bin/env bash
# Copies the hex color of a clicked pixel with hyprpicker, and reports it on stdout.
set -euo pipefail
# shellcheck source=lib.sh
source "$(dirname -- "$(readlink -f -- "${BASH_SOURCE[0]}")")/lib.sh"

color="$(flock -n "$runtime_dir/select.lock" hyprpicker -f hex 2>/dev/null || true)"
[[ "$color" =~ ^#[0-9A-Fa-f]{6}$ ]] || exit 0
printf '%s' "$color" | wl-copy >/dev/null 2>&1
printf 'ok\n%s' "$color"
