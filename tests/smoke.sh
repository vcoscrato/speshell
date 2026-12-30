#!/bin/bash
# Run only inside tests/Dockerfile. Nothing here needs access to the host session.
set -euo pipefail
[[ -e /.dockerenv && $SPESHELL_DIR == /speshell ]] || exit 2
trap 'echo "Failed at line $LINENO: $BASH_COMMAND" >&2; [[ -f /out/shell.log ]] && tail -50 /out/shell.log >&2' ERR
DBUS_SYSTEM_BUS_ADDRESS=$(dbus-daemon --session --fork --print-address=1)
export DBUS_SYSTEM_BUS_ADDRESS
printf '%s\n' 'output HEADLESS-1 mode 1920x1080' 'default_border none' 'xwayland disable' > /sway.conf
sway -c /sway.conf > /out/sway.log 2>&1 &
export SWAYSOCK="$XDG_RUNTIME_DIR/sway-ipc.$UID.$!.sock"
for _ in {1..100}; do
    for path in "$XDG_RUNTIME_DIR"/wayland-*; do
        if [[ -S $path ]]; then export WAYLAND_DISPLAY="$path"; break 2; fi
    done
    sleep 0.1
done
[[ -n ${WAYLAND_DISPLAY:-} ]] || { cat /out/sway.log >&2; exit 1; }
if [[ ${1:-} == --bare ]]; then shift; exec "$@"; fi
python /fixtures.py > /out/services.log 2>&1 &
if (( $# )); then exec "$@"; fi

shell() { timeout 10 speshell "$@"; }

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

config=/root/.config/speshell/config.ini
mkdir -p "${config%/*}"
# Observe the actual player arguments without a sound server.
cat >/usr/local/bin/pw-play <<'PLAYER'
#!/bin/bash
file=${!#}
test -s "$file" && echo "$file" >>/tmp/cues
PLAYER
chmod +x /usr/local/bin/pw-play
: >/tmp/cues
printf '[Bar]\nheight = invalid\n' > "$config"
speshell --no-duplicate > /out/shell.log 2>&1 &
shell_pid=$!
wait_for_reply invalid shell msg config status
sed 's/^position = top$/position = bottom/' /speshell/config.example.ini > "$config.new"
mv "$config.new" "$config"
wait_for_reply valid shell msg config status
grep -q '^clock[[:space:]]' <<< "$(shell panel list)"
if grep -q '^tools[[:space:]]' <<< "$(shell panel list)"; then exit 1; fi
shell --no-duplicate --daemonize

# A tiled app must leave room for the bar. Floating popups placed against the
# screen edge (such as Steam notifications) must be able to cover it.
foot --app-id=popup sh -c 'cat > /out/typed.txt' >/out/foot.log 2>&1 &
tiled_height() { swaymsg -t get_tree | jq -r '.. | objects | select(.app_id == "popup") | .rect.height'; }
wait_for_reply 1040 tiled_height

# shellcheck source=dashboard.sh
source /dashboard.sh

# Check the composited clock before and after moving the blank window over it.
# Offscreen snapshots alone would miss invisible or incorrectly stacked bars.
python -c '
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
swaymsg -q '[app_id=popup] kill'

expect Scratch msg notes create Scratch
expect ok msg notes set 'Olá, world!'
expect ok msg notes delete Scratch
expect ok msg notes undo
expect 'Olá, world!' msg notes get Scratch
wait_for_reply /speshell/themes/cosmos/hello.ogg head -1 /tmp/cues
shell timer start 1s Chime
wait_for_reply /speshell/sounds/timer.ogg tail -1 /tmp/cues
expect on msg notifications dnd on
notify-send -a Test 'Smoke test'
grep -q 'Smoke test' <<< "$(shell msg notifications list)"
shell timer start 5m Tea
shell timer pause Tea
grep -q '^paused .* Tea$' <<< "$(shell timer get)"
shell timer stop Tea
expect idle timer get
shell timer start 1s Silent
wait_for_reply idle shell timer get
grep -q 'Silent' <<< "$(shell msg notifications list)"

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
    grim /out/launcher-screen.png
    shell msg snap launcher /out/launcher-snapshot.png >/dev/null
    python -c '
from PIL import Image
for name in ("screen", "snapshot"):
    with Image.open(f"/out/launcher-{name}.png") as image:
        dark, light = image.crop((180, 650, 1740, 980)).convert("L").getextrema()
        if light - dark < 12:
            raise SystemExit(f"No orbits below the launcher in {name}")
'
    if [[ $(shell msg) == *", frames,"* ]]; then
        [[ $(shell msg frames) == *" frames, mean "* ]]
        [[ $(speshell msg fx-shaders) == *'failed: []' ]]
        scene() {
            local name=$1 theme=$2 result
            shift 2
            result=$(speshell msg fx-check "$name" "$theme" "out=/out/fx/$name/$theme" "$@")
            [[ $result == /out/fx/* ]] || { echo "$result" >&2; return 1; }
        }
        scene clock cosmos
        scene controls cosmos
        scene picks cosmos
        scene paint water size=640x360
        scene paint fire size=640x360
        scene launcher fire wall=/out/fx/paint/water/dark/polar-night.png panel=/out/cosmos.png times=0.25,0.6 close=0.4
        scene wallpaper christmas outgoing=/out/fx/paint/water/dark/polar-night.png incoming=/out/fx/paint/fire/dark/ember-dusk.png times=0.1,0.45
    fi
fi
# Start a virtual keyboard, give the compositor time to bind it, then type.
wtype -k Shift_L -s 400 -k Shift_L -s 150 '=2+3' -s 250
[[ $(shell msg snap launcher /out/launcher.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Return -s 250
[[ $(timeout 3 wl-paste --no-newline) == 5 ]]

# Capture the isolated output and verify the native clipboard receives the saved PNG.
expect off msg notifications dnd off
expect ok msg tool screenshot screen
wait_for_reply /speshell/sounds/screenshot.ogg tail -1 /tmp/cues
expect on msg notifications dnd on
[[ $(wc -l </tmp/cues) == 3 ]]
for _ in {1..60}; do
    if grep -qx image/png <<<"$(wl-paste --list-types 2>/dev/null)"; then break; fi
    sleep 0.1
done
wl-paste --type image/png --no-newline | python -c '
import sys
from pathlib import Path
file, = (Path.home() / "Pictures/Screenshots").glob("*.png")
assert file.read_bytes() == sys.stdin.buffer.read()
'

# The clipboard history keeps each copy and serves an older one back in every text format.
history() { shell clipboard list | cut -f2,3 | paste -sd'|'; }
wl-copy 'https://example.org/clip'
wait_for_reply $'link\thttps://example.org/clip|image\tImage · 1920 × 1080|text\t5' history
shell launcher open
sleep 1
[[ $(shell msg snap launcher /out/launcher-home.png) == *" saved"* ]]
shell launcher close
shell clipboard open
wtype -k Shift_L -s 400 -k Shift_L -s 150 '5' -s 200
[[ $(shell msg snap launcher /out/launcher-clipboard.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Tab -k Return -s 300
[[ $(timeout 3 wl-paste --no-newline) == 5 ]]
[[ $(wl-paste --list-types | sort | paste -sd,) == 'STRING,TEXT,UTF8_STRING,application/x-speshell-self,text/plain,text/plain;charset=utf-8' ]]
wait_for_reply $'text\t5|link' history
# When the clipboard empties, as when the app that copied quits, the newest copy returns.
wl-copy --clear
wait_for_reply 5 timeout 3 wl-paste --no-newline
# Enter pastes into the app that had the focus.
foot --app-id=paste sh -c 'cat > /out/pasted.txt' >/out/foot-paste.log 2>&1 &
focused_app() { swaymsg -t get_tree | jq -r '.. | objects | select(.focused == true) | .app_id'; }
wait_for_reply paste focused_app
shell clipboard open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'example' -s 200
[[ $(shell msg snap launcher /out/launcher-clipboard-link.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Return -s 600 -k Return
wait_for_reply https://example.org/clip cat /out/pasted.txt
swaymsg -q '[app_id=paste] kill'
# Shift+Delete forgets an entry.
shell clipboard open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'example' -s 200 -M shift -k Delete -m shift -s 300
shell launcher close
wait_for_reply $'text\t5|image' history
# Clearing the history takes a second press.
shell clipboard open
wtype -k Shift_L -s 400 -k Shift_L -s 150 -M ctrl -M shift -k Delete -m shift -m ctrl -s 300
[[ $(shell msg snap launcher /out/launcher-clear.png) == *" saved"* ]]
[[ $(history) == $'text\t5|image'* ]]
wtype -k Shift_L -s 400 -k Shift_L -s 150 -M ctrl -M shift -k Delete -m shift -m ctrl -s 300
cleared() { [[ -z $(history) ]] && echo yes; }
wait_for_reply yes cleared
[[ $(shell msg snap launcher /out/launcher-cleared.png) == *" saved"* ]]
shell launcher close

# Notes takes the keyboard, but no space from the tiled terminal. Check a
# complete round trip, including typing in the terminal after copy and close.
foot --app-id=writer sh -c 'cat > /out/after-notes.txt' >/out/foot-notes.log 2>&1 &
writer_size() { swaymsg -t get_tree | jq -r '.. | objects | select(.app_id == "writer") | "\(.rect.width)x\(.rect.height)"'; }
wait_for_reply 1920x1040 writer_size
shell notes open
sleep 0.5
[[ $(shell msg snap notes /out/notes.png) == "480x1120 saved"* ]]
[[ $(writer_size) == 1920x1040 ]]
notes_keys() { wtype -k Shift_L -s 400 -k Shift_L -s 100 "$@" -s 200; }
notes_keys 'ab' -k Left -k Tab -M shift -k Tab -m shift 'X'
expect aXb msg notes get
notes_keys -M ctrl -k n -m ctrl 'first' -k Return -M ctrl -k Tab -m ctrl 'second' -k F2 'Roadmap' -k Return
expect $'first\n    second' msg notes get Roadmap
notes_keys -M ctrl -k 2 -m ctrl
expect 'Olá, world!' msg notes get
notes_keys -M ctrl -k 1 -m ctrl
expect $'first\n    second' msg notes get
notes_keys -M ctrl -k p -m ctrl 'scratch' -k Down -k Return
expect aXb msg notes get
notes_keys -M ctrl -k p -m ctrl 'road' -k Return -M ctrl -k f -m ctrl 'SECOND' -k Escape -M ctrl -k c -m ctrl
wait_for_reply second timeout 3 wl-paste --no-newline
notes_keys -M ctrl -k e -m ctrl
[[ $(shell msg snap notes /out/notes-preview.png) == *" saved"* ]]
# Only Roadmap is in preview. Typing there must leave its text alone.
notes_keys -k Tab -M ctrl -k End -m ctrl '!' -M shift -k Tab -m shift 'ignored'
expect 'Olá, world!!' msg notes get Scratch
expect $'first\n    second' msg notes get
shell notes close
shell notes open
notes_keys -M ctrl -k p -m ctrl -k Escape -k F2 'Plan' -k Return 'ignored'
expect $'first\n    second' msg notes get Plan
expect ok msg notes delete Plan
expect ok msg notes undo
expect ok msg notes select Plan
notes_keys 'ignored'
expect $'first\n    second' msg notes get
notes_keys -M ctrl -M shift -k c -m shift -m ctrl -s 400 'returned' -k Return
wait_for_reply $'first\n    second' timeout 3 wl-paste --no-newline
wait_for_reply returned cat /out/after-notes.txt
shell launcher open
notes_keys 'scratchpad' -s 200 -k Return -s 500 '!'
expect 'aX!b' msg notes get
shell notes close
shell notes new
notes_keys 'undo this' -M ctrl -k period -m ctrl -k Up -k Return
[[ $(shell msg notes list) != *Note* ]]
notes_keys -M ctrl -k z -m ctrl
expect 'undo this' msg notes get Note
shell notes toggle
swaymsg -q '[app_id=writer] kill'

# Enter Tools by keyboard. A theme name there must stay local, even on Enter.
shell launcher open
wtype -k Shift_L -s 400 -k Shift_L -s 150 -k Tab -k Right -k Right -k Right -k Return -s 150 'fire' -s 200 -k Return -s 150
expect cosmos theme get
[[ $(shell msg snap launcher /out/launcher-no-match.png) == *" saved"* ]]
# Return to global search and open a panel by an alias.
wtype -k Shift_L -s 400 -k Escape -s 150 'calendar' -s 150 -k Return -s 500
[[ $(shell msg snap panel /out/launcher-calendar.png) == *" saved"* ]]
shell panel close

# The Network button is on the right of the bottom bar. Check the composited
# position, since a panel snapshot alone would also pass for a centered panel.
shell launcher open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'network' -s 150 -k Return -s 800
grim -g '0,900 1920x100' /out/launcher-network.png
shell panel close
shell panel open network
sleep 0.5
grim -g '0,900 1920x100' /out/ipc-network.png
shell panel close
python -c '
from PIL import Image, ImageChops
def bounds(source):
    with Image.open(f"/out/{source}-network.png") as image:
        rgb = image.convert("RGB")
        return ImageChops.difference(rgb, Image.new("RGB", rgb.size, rgb.getpixel((0, 0)))).getbbox()
launcher, ipc = bounds("launcher"), bounds("ipc")
assert launcher and launcher[0] > 1200 and launcher == ipc, (launcher, ipc)
'

# Browse without applying, then filter and commit a theme.
shell launcher open
wtype -k Shift_L -s 400 -k Shift_L -s 150 '!theme' -s 100 -k Down -s 300
expect cosmos theme get
[[ $(shell msg snap launcher /out/launcher-themes.png) == *" saved"* ]]
wtype -k Shift_L -s 400 ' fire' -s 200 -k Return
wait_for_reply fire shell theme get

# Tab chooses the full screen. An area would wait for someone to pick it.
shell launcher open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'screen' -s 300
[[ $(shell msg snap launcher /out/launcher-tools.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Tab -s 100 -k Return
for _ in {1..60}; do
    captures=(/root/Pictures/Screenshots/*.png)
    if (( ${#captures[@]} == 2 )); then break; fi
    sleep 0.1
done
(( ${#captures[@]} == 2 ))
shell theme set cosmos

wait_for_reply 'adapter=true' shell msg bluetooth status
wait_for_reply 'playing: Test Tone' shell msg media
# The fixture has no cover, duration or skip actions. Tab must reach playback directly.
shell panel open media
sleep 0.5
[[ $(shell msg snap panel /out/media.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Tab -s 150 -k Return
wait_for_reply 'paused: Test Tone' shell msg media
shell panel close
expect ok msg media toggle
wait_for_reply 'playing: Test Tone' shell msg media
# A browser's player stays, stopped and without a track, when the page is gone.
music() {
    busctl --user call org.mpris.MediaPlayer2.Music /org/mpris/MediaPlayer2 org.freedesktop.DBus.Mock UpdateProperties \
        'sa{sv}' org.mpris.MediaPlayer2.Player 2 PlaybackStatus s "$1" Metadata 'a{sv}' "${@:2}"
}
music Stopped 0
wait_for_reply 'nothing playing' shell msg media
music Playing 1 xesam:title s 'Test Tone'
wait_for_reply 'playing: Test Tone' shell msg media

# Browse another theme's wallpapers without committing, then apply both at once.
other=/root/.config/speshell/themes/fire/valley.jpg
mkdir -p "${other%/*}"
cp /speshell/themes/earth/light/jade-valley.jpg "$other"
sed 's/^drawWallpaper = false$/drawWallpaper = true/' "$config" > "$config.new"
mv "$config.new" "$config"
drawing_wallpaper() { [[ $(shell msg theme) != *'not drawn'* ]] && echo yes; }
wait_for_reply yes drawing_wallpaper
shell theme open
wtype -k Shift_L -s 400 -k Shift_L -s 150 -k Down -s 150 -k Down -s 800
[[ $(shell msg snap launcher /out/theme-preview.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Escape -s 150 -k Escape -s 350
expect cosmos theme get
shell theme open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'fire' -s 150 -k Tab -k Return -s 200 'valley' -s 200
expect cosmos theme get
[[ $(shell msg snap launcher /out/launcher-wallpapers.png) == *" saved"* ]]
wtype -k Shift_L -s 400 -k Escape -s 150 -k Tab -k Return -s 150 'valley' -s 150 -k Return
wait_for_reply "$other" shell wallpaper get
expect fire theme get
shell wallpaper open
wtype -k Shift_L -s 400 -k Shift_L -s 150 'ember' -s 150 -k Return
wait_for_reply /speshell/themes/fire/dark/ember-dusk.jpg shell wallpaper get
shell theme set cosmos

# A second shell must use the existing watcher, then take over when it exits.
python /fixtures.py First >> /out/services.log 2>&1 &
tray_ids() { "$@" msg tray list | cut -f2 | sort | paste -sd,; }
wait_for_reply First tray_ids shell
second() { timeout 10 env SPESHELL_SOCKET="$XDG_RUNTIME_DIR/second.sock" speshell "$@"; }
watcher() { busctl --user call org.freedesktop.DBus /org/freedesktop/DBus org.freedesktop.DBus GetNameOwner s org.kde.StatusNotifierWatcher; }
first_watcher=$(watcher)
second --no-duplicate --daemonize
wait_for_reply First tray_ids second
python /fixtures.py Second >> /out/services.log 2>&1 &
wait_for_reply First,Second tray_ids second
[[ $(watcher) == "$first_watcher" ]]
expect bye msg quit
wait "$shell_pid"
for _ in {1..60}; do
    if [[ $(watcher) != "$first_watcher" ]]; then break; fi
    sleep 0.1
done
[[ $(watcher) != "$first_watcher" ]]
python /fixtures.py Third >> /out/services.log 2>&1 &
wait_for_reply First,Second,Third tray_ids second
notify-send -a Test 'After handover'
grep -q 'After handover' <<< "$(second msg notifications list)"
# A fresh shell restores preview. Enter explicitly switches back to editing.
if ! grep -Fxq '*Plan' <<< "$(second msg notes list)"; then
    [[ $(second msg notes select Plan) == ok ]]
fi
second notes open
notes_keys 'ignored' -k Return '!'
[[ $(second msg notes get) == $'first\n    second!' ]]
[[ $(second msg quit) == bye ]]
echo 'Speshell smoke test passed'
