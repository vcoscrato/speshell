#!/bin/bash
# Exercise the actual CLI, daemon and Wayland surfaces without using the host session.
set -euo pipefail
trap 'echo "Failed at line $LINENO: $BASH_COMMAND" >&2' ERR
rig=$(dirname "$0")/rig.sh
name=speshell-smoke-$$
cache=${XDG_CACHE_HOME:-$HOME/.cache}/speshell-explore
mkdir -p "$cache"
out=${1:-$(mktemp -d "$cache/$name.XXXXXX")}
out=$(realpath -m "$out")
bin=/build/speshell
config=/root/.config/speshell/config.ini

run() { "$rig" run "$name" "$@"; }
shell() { run timeout 10 "$bin" "$@"; }

expect() {
    local expected=$1 actual
    shift
    actual=$(shell "$@")
    if [[ $actual != "$expected" ]]; then
        printf 'speshell %s returned %q, expected %q\n' "$*" "$actual" "$expected" >&2
        exit 1
    fi
}

wait_for_reply() {
    local expected=$1 actual
    shift
    for _ in {1..60}; do
        if actual=$("$@" 2>/dev/null) && [[ $actual == "$expected"* ]]; then return; fi
        sleep 0.1
    done
    echo "Timed out waiting for $* to start with '$expected', got '$actual'" >&2
    exit 1
}

cleanup() {
    local status=$?
    "$rig" stop "$name" || true
    if (( status )); then
        echo "Smoke test failed. See $out" >&2
        tail -50 "$out/bg.log" >&2 || true
    elif [[ -z ${1:-} ]]; then
        rm -rf -- "$out"
    fi
}

"$rig" start "$name" "${SPESHELL_BIN:?build the shell first}" "$out"
trap 'cleanup "${1:-}"' EXIT

# Both buses have services before the bar opens.
fixture() { docker exec -d "$name" /rig/env.sh "$@"; }
fixture netrig start
fixture mpris Music

# Invalid startup must recover in place when the user fixes the file.
run mkdir -p "${config%/*}"
run sh -c 'printf "[Bar]\\nheight = invalid\\n" > "$1"' sh "$config"
"$rig" bg "$name" "$bin" --no-duplicate
wait_for_reply invalid shell msg config status
run cp /speshell/config.example.ini /root/.config/speshell/fixed.ini
run sed -i 's/^position = top$/position = bottom/' /root/.config/speshell/fixed.ini
run mv /root/.config/speshell/fixed.ini "$config"
wait_for_reply valid shell msg config status
grep -q '^clock[[:space:]]' <<< "$(shell panel list)"
shell --no-duplicate --daemonize

# A tiled app must leave room for the bar. Floating popups placed against the
# screen edge (such as Steam notifications) must be able to cover it.
fixture foot --app-id=popup sleep 30
tiled_height() { run sh -c 'swaymsg -t get_tree | jq -r "$1"' sh '.. | objects | select(.app_id == "popup") | .rect.height'; }
wait_for_reply 1040 tiled_height

# Check the composited clock before and after moving the blank window over it.
# Offscreen snapshots alone would miss invisible or incorrectly stacked bars.
run python3 -c '
from PIL import Image
import subprocess
import time

def check_clock(name, visible):
    for _ in range(30):
        subprocess.run(["grim", "-g", "0,1040 1920x40", f"/out/{name}.png"], check=True)
        with Image.open(f"/out/{name}.png") as bar:
            # Foot snaps its height to whole rows, so only sample the clock text.
            dark, light = bar.crop((860, 10, 1060, 30)).convert("L").getextrema()
            if (visible and light - dark > 60) or (not visible and light == dark):
                return
        time.sleep(0.1)
    raise SystemExit(f"Expected clock visibility {visible}. See {name}.png")

check_clock("bar", True)
subprocess.run(["swaymsg", "-q", "[app_id=popup] floating enable, border none, resize set 320 px 100 px, move position 800 px 980 px"], check=True)
check_clock("popup", False)
'
run swaymsg -q '[app_id=popup] kill'

expect Scratch msg notes create Scratch
expect ok msg notes set 'Olá, world!'
expect ok msg notes delete Scratch
expect ok msg notes undo
expect 'Olá, world!' msg notes get Scratch
expect on msg notifications dnd on
run notify-send -a Test 'Smoke test'
grep -q 'Smoke test' <<< "$(shell msg notifications list)"
shell timer start 5m Tea
shell timer pause Tea
grep -q '^paused .* Tea$' <<< "$(shell timer get)"
shell timer stop Tea
expect idle timer get

for theme in cosmos fire; do
    shell theme set "$theme"
    expect "$theme" theme get
    shell panel open clock
    # Wait for the compositor to configure and draw the surface.
    sleep 0.6
    [[ $(shell msg snap panel "/out/$theme.png") == *" saved"* ]]
    shell panel close
done

shell theme set cosmos
shell launcher open
if [[ $(shell msg gl) != 'effects need the GL renderer' ]]; then
    # The orbits below the panel must reach both the real window and Slint's
    # offscreen framebuffer. The two captures can show different animation frames.
    sleep 1.6
    run grim /out/launcher-screen.png
    shell msg snap launcher /out/launcher-snapshot.png >/dev/null
    run python3 -c '
from PIL import Image
for name in ("screen", "snapshot"):
    with Image.open(f"/out/launcher-{name}.png") as image:
        dark, light = image.crop((180, 650, 1740, 980)).convert("L").getextrema()
        if light - dark < 12:
            raise SystemExit(f"No orbits below the launcher in {name}")
'
fi
# Start a virtual keyboard, give the compositor time to bind it, then type.
run wtype -k Shift_L -s 400 -k Shift_L -s 150 '=2+3' -s 250
[[ $(shell msg snap launcher /out/launcher.png) == *" saved"* ]]
run wtype -k Shift_L -s 400 -k Return -s 250
[[ $(run timeout 3 wl-paste --no-newline) == 5 ]]

wait_for_reply 'adapter=true' shell msg bluetooth status
wait_for_reply 'playing: Test Tone in A' shell msg media
expect ok msg media toggle
wait_for_reply 'paused: Test Tone in A' shell msg media

# A second shell must use the existing watcher, then take over when it exits.
fixture sni First --by-path
tray_ids() { "$@" msg tray list | cut -f2 | sort | paste -sd,; }
wait_for_reply First_status_icon_1 tray_ids shell
second() { run timeout 10 env SPESHELL_SOCKET=/run/rig/second.sock "$bin" "$@"; }
watcher() { run busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus GetNameOwner s org.kde.StatusNotifierWatcher; }
first_watcher=$(watcher)
second --no-duplicate --daemonize
wait_for_reply First_status_icon_1 tray_ids second
fixture sni Second --pixmap
wait_for_reply First_status_icon_1,Second_status_icon_1 tray_ids second
[[ $(watcher) == "$first_watcher" ]]
expect bye msg quit
for _ in {1..60}; do
    if [[ $(watcher) != "$first_watcher" ]]; then break; fi
    sleep 0.1
done
[[ $(watcher) != "$first_watcher" ]]
fixture sni Third --pixmap
wait_for_reply First_status_icon_1,Second_status_icon_1,Third_status_icon_1 tray_ids second
run notify-send -a Test 'After handover'
grep -q 'After handover' <<< "$(second msg notifications list)"
[[ $(second msg quit) == bye ]]
echo 'Speshell smoke test passed'
