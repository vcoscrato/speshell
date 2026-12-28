target := env("CARGO_TARGET_DIR", justfile_directory() / "target")
bin := target / "release" / "speshell"
features := ""
dev := env("XDG_CACHE_HOME", env("HOME") / ".cache") / "speshell-dev"
export RUFF_CACHE_DIR := dev / "ruff"

[private]
default:
    @just --list

# Check Rust, shell scripts and Python.
lint:
    cargo fmt --all --check
    cargo clippy --workspace --release --all-targets --all-features --quiet -- -D warnings
    # The website's shell too, where Rust compiles for browsers.
    [ ! -d "$(rustc --print target-libdir --target wasm32-unknown-unknown)" ] || python3 site/build.py --check
    shellcheck -x -P SCRIPTDIR $(git ls-files '*.sh') shell/greeter/speshell-greeter shell/greeter/speshell-greeter-theme \
        packaging/speshell-greeter-theme.generator
    ruff check --quiet --select E,F,W,B,UP,SIM --ignore E501 $(git ls-files '*.py')
    ruff format --quiet --check --line-length 120 $(git ls-files '*.py')

# Test both the shell and the standalone manager.
test:
    cargo test --workspace --release --quiet

# Format the Rust and the Python as lint expects.
format:
    cargo fmt --all
    ruff format --quiet --line-length 120 $(git ls-files '*.py')

# Build the shell and the manager.
build:
    cargo build --workspace --release --locked --features {{quote(features)}}

# Preview the shell on the current display with private config and D-Bus.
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
    exec env DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null XDG_RUNTIME_DIR="{{ dev }}/run" WAYLAND_DISPLAY="$display" XDG_CONFIG_HOME="{{ dev }}/config" \
        XDG_DATA_HOME="{{ dev }}/data" SPESHELL_SOCKET="{{ dev }}/run/ipc.sock" \
        dbus-run-session -- "{{ bin }}" {{ args }}

# Run the isolated Wayland test. Pass an output directory to keep logs and screenshots there.
[positional-arguments]
smoke out=(dev / "smoke") *command: build
    mkdir -p {{quote(out)}}
    docker build --quiet -t speshell-smoke tests
    shift && docker run --rm -i --network=none --shm-size=512m \
        -v "{{absolute_path(bin)}}:/usr/local/bin/speshell:ro" -v "$PWD/shell:/speshell:ro" \
        -v {{quote(absolute_path(out) + ":/out")}} speshell-smoke "$@"

# Test the login and lock gate in the same container. Pass an output directory to keep logs and screenshots there.
gate out=(dev / "gate"):
    just smoke {{quote(out)}} --bare /gate.sh

# Build the website, with the shell in it. Pass --serve to open it at http://localhost:8080, --dev to build faster.
site *args:
    uv run --script site/build.py {{ args }}

# Build the website and put it online, at speshell.vcoscrato.com.
site-publish:
    @command -v wrangler > /dev/null || { echo "Publishing the website needs wrangler." >&2; exit 1; }
    just site
    wrangler deploy --config site/wrangler.jsonc --assets {{quote(target / "site/out")}}

# Compare with Quickshell. Use desktop, laptop or laptop-battery to record this run in benchmarks/.
bench machine="": build
    python benchmarks/bench.py "{{bin}}" {{quote(machine)}}

# Render one or all themes’ wallpapers, and the skies their panels show, on Wayland.
paint theme="":
    #!/bin/sh
    set -e
    cargo build --workspace --release --locked --features paint --features {{quote(features)}}
    theme="{{ theme }}"
    themes=$(for frag in src/themes/${theme:-*}/shaders/[[:lower:]]*.frag; do [ -f "$frag" ] || continue; d=$(basename "$(dirname "$(dirname "$frag")")"); [ "$d" = fx ] || echo "$d"; done | sort -u)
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
        rendered=$("{{ bin }}" msg fx-check paint "$theme" out="$scratch/png" size="${WIDTH:-3840}x${HEIGHT:-2160}")
        case $rendered in "" | error:*) echo "paint $theme: ${rendered:-no answer; see the log}" >&2; cat "$scratch/log" >&2; exit 1 ;; esac
        for picture in $rendered; do
            echo "paint $theme: $out/$picture.jpg"
            mkdir -p "$(dirname "$out/$picture")"
            magick "$scratch/png/$picture.png" -quality 92 "$out/$picture.jpg"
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
