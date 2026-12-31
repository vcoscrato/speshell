# shellcheck shell=bash
# The dashboard, and the shell without its bar. smoke.sh sources this while a tiled window, which
# keeps what is typed in /out/typed.txt, is all there is on the screen. Its bar is at the bottom.

keys() { wtype -k Shift_L -s 400 -k Shift_L -s 150 "$@" -s 300; }

# shellcheck disable=SC2154 # smoke.sh sets config
set_bar() {
    sed "/^\[Bar\]/,/^\[/ s/^$1 = .*/$1 = $2/" "$config" > "$config.new"
    mv "$config.new" "$config"
}

# What a capture shows: "bare" for nothing of Speshell, else "overview" or "page" for the dashboard, by the row of the
# weekdays, whose letters are apart, and "other" without the dashboard.
showing() {
    grim /out/showing.png
    python -c '
from PIL import Image
with Image.open("/out/showing.png") as image:
    image = image.convert("RGB")
flat = lambda *box: all(low == high for low, high in image.crop(box).getextrema())
letters = [58, 115, 171, 230, 287, 342, 398]
weekdays = lambda y: all(not flat(x - 9, y, x + 9, y + 14) for x in letters) and all(flat(x + 14, y, x + 40, y + 14) for x in letters[:-1])
if image.getpixel((228, 30)) != (36, 36, 36):
    print("overview" if any(weekdays(y) for y in range(300, 326)) else "page")
else:
    print("bare" if flat(300, 0, 1920, 1070) else "other")
'
}

same() { [[ $(sha256sum < "$1") == $(sha256sum < "$2") ]]; }
typed() { tail -n 1 /out/typed.txt; }

for _ in 1 2; do
    set_bar enabled false
    wait_for_reply 1080 tiled_height
    set_bar enabled true
    wait_for_reply 1040 tiled_height
done

set_bar enabled false
wait_for_reply 1080 tiled_height
wait_for_reply bare showing

# Without a bar, the whole edge is outside the dropdown.
shell panel open network
wait_for_reply other showing
python /click.py 300 1078
wait_for_reply bare showing

# Keep awake holds without a bar or a wallpaper to hold it on.
shell msg awake on > /dev/null
[[ $(shell msg idle) == *inhibitor=true* ]]
shell msg awake off > /dev/null
[[ $(shell msg idle) == *inhibitor=false* ]]

# Only what lasts and can't be seen otherwise brings the pill: not a timer.
printf '%s\n' '#!/usr/bin/python' 'import signal' 'signal.signal(signal.SIGINT, lambda *_: exit())' 'signal.pause()' > /usr/local/bin/gpu-screen-recorder
chmod +x /usr/local/bin/gpu-screen-recorder
pill() {
    grim -g '760,1030 400x50' /out/pill.png
    python -c '
from PIL import Image
low, high = Image.open("/out/pill.png").convert("L").getextrema()
print("shown" if high - low > 60 else "gone")
'
}
shell timer start 5m Tea
sleep 0.5
[[ $(pill) == gone ]]
expect ok msg tool record screen
sleep 0.5
# It isn't to be in the recording, unless the settings want it there.
[[ $(pill) == gone ]]
sed -i 's/^showInRecordings = .*/showInRecordings = true/' "$config"
wait_for_reply shown pill
shell dashboard open
sleep 0.5
[[ $(pill) == gone ]]
shell dashboard close
wait_for_reply shown pill
expect ok msg tool record stop
wait_for_reply gone pill
shell timer stop Tea
shell msg notifications clear

for theme in cosmos fire; do
    shell theme set "$theme"
    shell dashboard open
    wait_for_reply overview showing
    cp /out/showing.png "/out/dashboard-$theme.png"
    for page in network power audio notifications; do
        shell dashboard open "$page"
        wait_for_reply page showing
        cp /out/showing.png "/out/dashboard-$theme-$page.png"
    done
    if same "/out/dashboard-$theme-network.png" "/out/dashboard-$theme-power.png"; then exit 1; fi
    shell dashboard close
    wait_for_reply bare showing
done
if shell dashboard open nothing 2> /dev/null; then exit 1; fi
[[ $(showing) == bare ]]

# The strip's first button goes back to the Overview.
shell dashboard open network
wait_for_reply page showing
python /click.py 33 234
wait_for_reply overview showing
shell dashboard close

# Escape goes from a page to the Overview, and out; then the window below has the keyboard.
shell dashboard open network
keys -k Escape
wait_for_reply overview showing
keys -k Escape
wait_for_reply bare showing
keys 'after' -k Return
wait_for_reply after typed

# Each takes the place of the one before.
shell dashboard open
shell launcher open
sleep 0.5
keys -k Escape
wait_for_reply bare showing

# The notes are open beside it: the last to come or to be clicked has the keyboard, and Escape closes both.
notes_text() { shell notes get; }
shell notes open
shell notes create Beside
shell dashboard open
shell notes open
sleep 0.5
keys 'both'
wait_for_reply both notes_text
wait_for_reply overview showing
python /click.py 230 80
keys 'lost'
python /click.py 1700 500
keys ' ways'
wait_for_reply 'both ways' notes_text
keys -k Escape
wait_for_reply bare showing
shell notes open
shell dashboard open
sleep 0.5
keys -k Escape
wait_for_reply bare showing
# Under its cards is outside too, also when the click takes the keyboard from the notes.
shell dashboard open
shell notes open
sleep 0.5
python /click.py 230 1040
wait_for_reply bare showing
shell notes delete Beside

for _ in {1..10}; do shell dashboard; done
wait_for_reply bare showing

# Asked for alone, the dashboard shows its Overview, and a closed page leaves it.
for back in 'dashboard open' 'panel close'; do
    shell dashboard open network
    wait_for_reply page showing
    # shellcheck disable=SC2086
    shell $back
    wait_for_reply overview showing
done

# A timer begun on its page, and a tray menu whose app quits, are done with it.
shell timer new
wait_for_reply page showing
keys '5 Tea' -k Return
wait_for_reply overview showing
grep -q ' Tea$' <<< "$(shell timer get)"
shell timer stop Tea

python /fixtures.py Menu >> /out/services.log 2>&1 &
menu_app=$!
menu_key() { shell msg tray list | grep -o '^[^[:space:]]*Menu[^[:space:]]*'; }
wait_for_reply org.kde menu_key
shell msg tray menu "$(menu_key)" > /dev/null
wait_for_reply page showing
# Into the submenu, the first entry, and out one step at a time.
cp /out/showing.png /out/tray-menu.png
keys -k Tab -k Return
[[ $(showing) == page ]]
cp /out/showing.png /out/tray-submenu.png
if same /out/tray-menu.png /out/tray-submenu.png; then exit 1; fi
keys -k Escape
[[ $(showing) == page ]]
keys -k Escape
wait_for_reply overview showing
# The app has no Activate, so a click shows its menu here too.
shell msg tray activate "$(menu_key)" > /dev/null
wait_for_reply page showing
kill "$menu_app"
wait_for_reply overview showing

# A USB stick comes, shows its menu, and is unmounted and turned off to leave.
python /fixtures.py Drive >> /out/services.log 2>&1 &
udisks=$!
sticks() { shell msg drives | cut -f 2-; }
wait_for_reply $'HOLIDAY\tOpen, Eject' sticks
expect ok msg drives menu HOLIDAY
wait_for_reply page showing
cp /out/showing.png /out/drive-menu.png
expect ok msg drives eject HOLIDAY
gone() { [[ -z $(sticks) ]] && echo gone; }
wait_for_reply gone gone
wait_for_reply overview showing
kill "$udisks"

# A player with all there is to show.
expect ok msg media toggle
python /fixtures.py Player >> /out/services.log 2>&1 &
player=$!
wait_for_reply 'playing: Moonlight Sonata' shell msg media
[[ $(shell msg snap panel /out/dashboard-player.png) == *" saved"* ]]
kill "$player"
wait_for_reply 'paused: Test Tone' shell msg media
expect ok msg media toggle

# The bar comes and changes its width, and the dashboard stays.
set_bar enabled true
wait_for_reply 1040 tiled_height
[[ $(showing) == overview ]]
set_bar width 60
sleep 0.5
[[ $(showing) == overview ]]
set_bar width 100
shell dashboard close

# On a small screen it keeps to it.
set_bar enabled false
wait_for_reply 1080 tiled_height
swaymsg -q output HEADLESS-1 mode 740x600
sleep 0.5
shell dashboard open clock
sleep 0.5
[[ $(shell msg snap panel /out/dashboard-narrow.png) == *" saved"* ]]
swaymsg -q output HEADLESS-1 mode 1920x1080
wait_for_reply overview showing

# Pinned, the windows make room for it and keep the keyboard, and a click among them leaves it there.
tiled_left() { swaymsg -t get_tree | jq -r '.. | objects | select(.app_id == "popup") | .rect.x'; }
shell dashboard pin
wait_for_reply 456 tiled_left
python /click.py 1200 700
keys 'beside' -k Return
wait_for_reply beside typed
wait_for_reply overview showing
# A panel that is asked for has the keyboard until then.
shell dashboard open network
wait_for_reply page showing
keys -k Escape
wait_for_reply overview showing
keys 'still' -k Return
wait_for_reply still typed
# A click in it takes the keyboard, and Escape gives it back.
python /click.py 230 80
keys -k Escape
sleep 0.5
keys 'again' -k Return
wait_for_reply again typed
wait_for_reply overview showing
shell launcher open
sleep 0.5
keys -k Escape
wait_for_reply overview showing
shell dashboard
wait_for_reply 0 tiled_left
wait_for_reply bare showing
shell dashboard
wait_for_reply 456 tiled_left
shell dashboard pin
wait_for_reply 0 tiled_left
keys -k Escape
wait_for_reply bare showing
set_bar enabled true
wait_for_reply 1040 tiled_height
shell theme set cosmos
expect cosmos theme get
