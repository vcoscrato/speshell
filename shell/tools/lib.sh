# shellcheck shell=bash
# Shared by native Speshell's capture tools, run with the active theme and [Tools]
# settings in SPESHELL_* variables. Run by hand, they fall back to plain defaults.

if [[ -z "${XDG_RUNTIME_DIR:-}" ]]; then
  printf '%s: XDG_RUNTIME_DIR is not set\n' "${0##*/}" >&2
  exit 1
fi
runtime_dir="$XDG_RUNTIME_DIR/speshell"
mkdir -m 0700 "$runtime_dir" 2>/dev/null || [[ -d "$runtime_dir" ]]

# Prints the area the user drags out, as "X,Y WxH", or nothing when they cancel or
# another selection is already open.
select_region() {
  flock -n "$runtime_dir/select.lock" slurp -b "${SPESHELL_SELECT_SHADE:-#00000066}" \
    -c "${SPESHELL_SELECT_BORDER:-#ffffffff}" -s "${SPESHELL_SELECT_FILL:-#ffffff22}" \
    -B "${SPESHELL_SELECT_BOXES:-#ffffff22}" -w 2 2>/dev/null || true
}

# The focused monitor, for whole-screen capture: from Speshell, else from Hyprland.
focused_output() {
  if [[ -n "${SPESHELL_OUTPUT:-}" ]]; then
    printf '%s' "$SPESHELL_OUTPUT"
  elif command -v hyprctl >/dev/null 2>&1; then
    hyprctl activeworkspace -j 2>/dev/null | sed -n 's/^ *"monitor": *"\([^"]*\)".*/\1/p'
  fi
}

# A file in the user's XDG folder ($1, e.g. PICTURES) under $2, named $3 plus the time.
timestamped_file() {
  local base folder="${1,,}"
  base="$(xdg-user-dir "$1" 2>/dev/null || true)"
  [[ -n "$base" && "$base" != "$HOME" ]] || base="$HOME/${folder^}"
  mkdir -p "$base/$2"
  printf '%s/%s/%s_%s' "$base" "$2" "$3" "$(date +%Y-%m-%d_%H-%M-%S)"
}
