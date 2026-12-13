# Where cargo builds: CARGO_TARGET_DIR, else target/ in the checkout.
target := env("CARGO_TARGET_DIR", justfile_directory() / "target")
bin := target / "release" / "speshell"
# A dev shell's scratch: its config, data, runtime files, and log.
dev := env("XDG_CACHE_HOME", env("HOME") / ".cache") / "speshell-dev"
export RUFF_CACHE_DIR := dev / "ruff"

[private]
default:
    @just --list

# Check the Rust's formatting and lints, every script, and the Python; any warning fails.
lint:
    cargo fmt --check
    cargo clippy --release --all-targets --quiet -- -D warnings
    shellcheck -x -P SCRIPTDIR $(git ls-files '*.sh') shell/greeter/speshell-greeter shell/greeter/speshell-greeter-theme \
        packaging/speshell-greeter-theme.generator
    ruff check --quiet --select E,F,W,B,UP,SIM --ignore E501 $(git ls-files '*.py') shell/system/speshell-system
    ruff format --quiet --check --line-length 120 $(git ls-files '*.py') shell/system/speshell-system

# Run the Rust's tests and the Python ones for speshell-system.
test:
    cargo test --release --quiet
    python3 -B -m unittest discover --quiet --start-directory tests --pattern 'test_*.py'

# Format the Rust and the Python as lint expects.
format:
    cargo fmt
    ruff format --quiet --line-length 120 $(git ls-files '*.py') shell/system/speshell-system

# Build the shell.
build:
    cargo build --release

# Run this checkout's shell beside the session's, on its own socket and session bus, with scratch config, data, and runtime files in ~/.cache/speshell-dev.
run *args: build
    #!/bin/sh
    set -e
    run=${XDG_RUNTIME_DIR:?}
    mkdir -p "{{ dev }}/config/speshell" "{{ dev }}/data" "{{ dev }}/run"
    chmod 700 "{{ dev }}/run"
    # Lit, the night light would take the screens' gamma from the session's Speshell.
    if [ -f "${XDG_CONFIG_HOME:-$HOME/.config}/speshell/config.ini" ]; then
        awk '/^[[:space:]]*\[/ { section = $0 } !(section ~ /^[[:space:]]*\[NightLight\]/ && /^[[:space:]]*enabled[[:space:]]*=/)' \
            "${XDG_CONFIG_HOME:-$HOME/.config}/speshell/config.ini" > "{{ dev }}/config/speshell/config.ini"
    fi
    # Runtime files of its own (the clipboard history, the tools' recordings), with the
    # session's Wayland, Hyprland and sound sockets.
    case ${WAYLAND_DISPLAY:-wayland-0} in /*) display=$WAYLAND_DISPLAY ;; *) display=$run/${WAYLAND_DISPLAY:-wayland-0} ;; esac
    for socket in hypr pulse; do
        if [ -e "$run/$socket" ]; then ln -sfn "$run/$socket" "{{ dev }}/run/$socket"; fi
    done
    exec env XDG_RUNTIME_DIR="{{ dev }}/run" WAYLAND_DISPLAY="$display" XDG_CONFIG_HOME="{{ dev }}/config" \
        XDG_DATA_HOME="{{ dev }}/data" SPESHELL_SOCKET="{{ dev }}/run/ipc.sock" \
        dbus-run-session -- "{{ bin }}" {{ args }}

# The test rig (tests/rig/rig.sh), its binary the shell just built.
rig *args: build
    SPESHELL_BIN="{{ bin }}" tests/rig/rig.sh {{ args }}

# Run the desktop smoke test in Docker. Supply an output directory to keep the log and snapshots.
smoke *args: build
    SPESHELL_BIN="{{ bin }}" tests/rig/smoke.sh {{ args }}

# Render a theme's paintings into its wallpapers, shell/themes/THEME/*.jpg (or into PAINT_OUT), at WIDTH x HEIGHT (3840x2160); no theme: every theme's. Needs Wayland.
paint theme="": build
    #!/bin/sh
    set -e
    theme="{{ theme }}"
    themes=$(for frag in src/themes/${theme:-*}/shaders/[[:lower:]]*.frag; do [ -f "$frag" ] && basename "$(dirname "$(dirname "$frag")")"; done | sort -u)
    [ -n "$themes" ] || { echo "no paintings for ${theme:-any theme}" >&2; exit 1; }
    scratch=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/speshell-paint.XXXXXX")
    chmod 700 "$scratch"
    run=${XDG_RUNTIME_DIR:?}
    case ${WAYLAND_DISPLAY:-wayland-0} in /*) display=$WAYLAND_DISPLAY ;; *) display=$run/${WAYLAND_DISPLAY:-wayland-0} ;; esac
    # A shell of its own draws them in its GL context, touching nothing of the session's.
    export SPESHELL_SOCKET="$scratch/ipc.sock"
    env XDG_RUNTIME_DIR="$scratch" WAYLAND_DISPLAY="$display" XDG_CONFIG_HOME="$scratch/config" XDG_DATA_HOME="$scratch/data" \
        DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null dbus-run-session -- "{{ bin }}" > "$scratch/log" 2>&1 &
    shell=$!
    trap '"{{ bin }}" msg quit > /dev/null 2>&1 || kill "$shell" 2> /dev/null; wait "$shell" 2> /dev/null; rm -rf "$scratch"' EXIT
    for _ in $(seq 100); do [ -S "$SPESHELL_SOCKET" ] && break; sleep 0.1; done
    for theme in $themes; do
        out=${PAINT_OUT:-shell/themes/$theme}
        mkdir -p "$out"
        rendered=$("{{ bin }}" msg fx-check paint "$theme" out="$scratch/png" size="${WIDTH:-3840}x${HEIGHT:-2160}")
        case $rendered in "" | error:*) echo "paint $theme: ${rendered:-no answer; see the log}" >&2; cat "$scratch/log" >&2; exit 1 ;; esac
        for png in $rendered; do
            echo "paint $theme: $out/$(basename "$png" .png).jpg"
            magick "$png" -quality 92 "$out/$(basename "$png" .png).jpg"
        done
    done

# Remove the build and the dev shell's scratch.
clean:
    cargo clean
    rm -rf "{{ dev }}"

# Build and install a package from this checkout, uncommitted changes included.
local-package-install:
    #!/bin/sh
    set -e
    # makepkg -e skips prepare(), which fetches the crates for an offline build.
    cargo fetch --locked
    dir=$(mktemp -d "${XDG_CACHE_HOME:-$HOME/.cache}/speshell-local.XXXXXX")
    trap 'rm -rf "$dir"' EXIT
    # The checkout as a commit would take it, over HEAD's history for pkgver: what git
    # ignores, such as target/, stays out.
    cp "$(git rev-parse --git-path index)" "$dir/index"
    GIT_INDEX_FILE="$dir/index" git add -A
    tree=$(GIT_INDEX_FILE="$dir/index" git write-tree)
    git clone --quiet --no-checkout . "$dir/src/speshell"
    git archive "$tree" | tar -x -C "$dir/src/speshell"
    cp packaging/PKGBUILD "$dir/"
    (cd "$dir" && makepkg -efsi)
    echo "Installed. speshell relaunch starts the new one."
