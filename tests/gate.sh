#!/bin/bash
# The login and lock gate, run only inside tests/Dockerfile through `smoke.sh --bare`: the
# launcher with stub hosts, the greeter against a mock greetd on two outputs, the packaged
# launcher hosting it in Sway, and the session lock with logind faked on the system bus.
set -euo pipefail
[[ -e /.dockerenv && $SPESHELL_DIR == /speshell ]] || exit 2
out=/out/gate
rm -rf "$out"
mkdir -p "$out"
logs() {
    local log
    for log in "$out"/*.log; do
        echo "== $log" >&2
        tail -20 "$log" >&2
    done
}
trap 'echo "Failed at line $LINENO: $BASH_COMMAND" >&2; logs' ERR

fail() {
    echo "$*" >&2
    exit 1
}

wait_for() {
    local what=$1
    shift
    for _ in {1..100}; do
        if "$@" >/dev/null 2>&1; then return; fi
        sleep 0.1
    done
    fail "Timed out waiting for $what"
}

# Type through a fresh virtual keyboard once the compositor has bound it.
keys() { wtype -k Shift_L -s 400 -k Shift_L -s 150 "$@" -s 300; }

outputs() { swaymsg -t get_outputs | jq -r '.[].name'; }

# Leaves exactly two outputs, side by side.
two_outputs() {
    while (($(outputs | wc -l) < 2)); do swaymsg -q create_output; done
    local x=0 name
    for name in $(outputs); do
        swaymsg -q output "$name" mode 1280x720 position "$x" 0
        x=$((x + 1280))
    done
}

click() {
    swaymsg -q seat - cursor set "$1" "$2"
    swaymsg -q seat - cursor press button1
    swaymsg -q seat - cursor release button1
}

# Whether a capture shows more than a flat colour, as once a screen is drawn.
busy() {
    python -c '
import sys
from PIL import Image, ImageStat
with Image.open(sys.argv[1]) as image:
    sys.exit(0 if max(ImageStat.Stat(image.convert("RGB")).stddev) > 4 else 1)
' "$1"
}
drawn() { grim -o "$1" "$out/probe.png" && busy "$out/probe.png"; }

# ── The launcher, with stub hosts ──

stubs=$(mktemp -d)
mkdir -p "$stubs/bin" "$stubs/run"
for tool in dirname readlink cat; do ln -s "$(command -v "$tool")" "$stubs/bin/$tool"; done
stub() {
    printf '#!/bin/sh\n%s\n' "$2" >"$stubs/bin/$1"
    chmod +x "$stubs/bin/$1"
}
stub speshell 'exit 0'
stub systemctl "echo \"systemctl \$*\" >>$stubs/calls"
stub logger "echo \"logger \$*\" >>$stubs/calls"
stub sway "echo \"sway \$*\" >>$stubs/calls; cat \"\$2\" >>$stubs/calls"
stub start-hyprland "echo \"start-hyprland \$* \$XKB_DEFAULT_LAYOUT|\$XKB_DEFAULT_VARIANT|\$XKB_DEFAULT_MODEL|\$XKB_DEFAULT_OPTIONS \$LANG\" >>$stubs/calls"
launcher() {
    : >"$stubs/calls"
    env -i PATH="$stubs/bin" XDG_RUNTIME_DIR="$stubs/run" /bin/sh /speshell/greeter/speshell-greeter "$@" 2>"$stubs/stderr"
}
mkdir -p /etc/X11/xorg.conf.d /etc/speshell
cat >/etc/X11/xorg.conf.d/00-keyboard.conf <<'EOF'
Section "InputClass"
        Identifier "system-keyboard"
        MatchIsKeyboard "on"
#       Option "XkbLayout" "de"
        Option "XkbLayout" "br,us"
        Option "XkbModel" "abnt2"
        Option "XkbVariant" ",intl"
        Option "XkbOptions" "grp:alt_shift_toggle"
EndSection
EOF
echo 'LANG="pt_BR.UTF-8"' >/etc/locale.conf
echo 'input type:keyboard xkb_numlock enabled' >/etc/speshell/greeter.sway
echo 'hl.config({})' >/etc/speshell/greeter.lua

# Each explicit host wins with both installed and both overridden.
launcher --host sway
[[ $(cat "$stubs/calls") == "sway --config $stubs/run/speshell-greeter.sway
input type:keyboard xkb_layout \"br,us\"
input type:keyboard xkb_variant \",intl\"
input type:keyboard xkb_model \"abnt2\"
input type:keyboard xkb_options \"grp:alt_shift_toggle\"
include \"/speshell/greeter/sway.conf\"
include /etc/speshell/greeter.sway" ]] || fail "sway host: $(cat "$stubs/calls")"
launcher --host hyprland
grep -qx 'systemctl --user --runtime --quiet mask xdg-desktop-portal.service xdg-desktop-portal-hyprland.service' "$stubs/calls"
grep -qx 'start-hyprland -- --config /speshell/greeter/hyprland.lua br,us|,intl|abnt2|grp:alt_shift_toggle pt_BR.UTF-8' "$stubs/calls" ||
    fail "hyprland host: $(cat "$stubs/calls")"
# Invalid arguments and missing hosts fail clearly, in the journal too, and never fall back.
for args in "" "--host" "--host kde" "--host sway extra" "--sway"; do
    # shellcheck disable=SC2086
    if launcher $args; then fail "launcher $args started"; else (($? == 2)) || fail "launcher $args: wrong status"; fi
    grep -q 'usage: speshell-greeter --host hyprland|sway' "$stubs/stderr"
done
rm "$stubs/bin/sway"
if launcher --host sway; then fail 'started without sway'; fi
grep -qx 'speshell-greeter: Sway is not installed' "$stubs/stderr"
grep -qx 'logger -t speshell-greeter -p user.err -- Sway is not installed' "$stubs/calls"
[[ $(grep -c start-hyprland "$stubs/calls") == 0 ]]
rm "$stubs/bin/start-hyprland"
if launcher --host hyprland; then fail 'started without Hyprland'; fi
grep -q 'Hyprland is not installed' "$stubs/stderr"
rm "$stubs/bin/speshell"
if launcher --host hyprland; then fail 'started without speshell'; fi
grep -q 'speshell is not on PATH' "$stubs/stderr"
rm /etc/speshell/greeter.sway /etc/speshell/greeter.lua
echo 'launcher: ok'

# ── The greeter, against a mock greetd ──

useradd -m -u 1000 -s /bin/bash -c 'Test User' tester
mkdir -p /usr/share/wayland-sessions /var/lib/speshell/greeter
cd /usr/share/wayland-sessions
printf '[Desktop Entry]\nName=Alpha\nExec=alpha-session\n' >alpha.desktop
printf '[Desktop Entry]\nName=Beta\nExec=beta-session --flag "two words"\nDesktopNames=Beta;Test;\n' >beta.desktop
printf '[Desktop Entry]\nName=Gone\nExec=gone\nTryExec=/nonexistent/gone\n' >gone.desktop
printf '[Desktop Entry]\nName=Hidden\nExec=hidden\nNoDisplay=true\n' >hidden.desktop
cd /
state=/var/lib/speshell/greeter/state.json
greetd_state=$(mktemp -d)
python /gate.py greetd /run/greetd.sock "$out/greetd.jsonl" "$greetd_state" >"$out/greetd.log" 2>&1 &
wait_for greetd test -S /run/greetd.sock
heard() { jq -c '[.type, (.response // .username // empty)]' "$out/greetd.jsonl" | paste -sd' '; }

greeter() {
    local name=$1
    shift
    : >"$out/greetd.jsonl"
    env GREETD_SOCK=/run/greetd.sock LANG=C.UTF-8 "$@" speshell --greeter >"$out/greeter-$name.log" 2>&1 &
    greeter_pid=$!
    wait_for "the login on $(outputs | head -1)" drawn "$(outputs | head -1)"
}

ended() { ! kill -0 "$greeter_pid" 2>/dev/null; }

expect_login() {
    local expected=$1
    wait_for 'the greeter to exit' ended
    wait "$greeter_pid" || fail "the greeter exited with $?"
    [[ $(heard) == "$expected" ]] || fail "greetd heard $(heard), expected $expected"
}

started='["start_session"]'
two_outputs
first=$(outputs | sed -n 1p)
second=$(outputs | sed -n 2p)
echo '{"session": "beta"}' >"$state"

# Uninterrupted: the first key works at once, the last successful session is picked, a second
# Enter asks nothing more, and the selection is saved once greetd accepts it.
greeter plain
grim -o "$first" "$out/login.png"
wtype -M capslock -s 1500 -m capslock &
caps=$!
sleep 1
grim -o "$first" "$out/login-caps.png"
wait "$caps"
python -c '
from PIL import Image, ImageChops
a, b = (Image.open(f"/out/gate/{n}.png").convert("RGB") for n in ("login", "login-caps"))
assert ImageChops.difference(a, b).getbbox(), "Caps Lock changed nothing"
'
keys 'abcdef' -k Return -k Return
expect_login '["create_session","tester"] ["post_auth_message_response","abcdef"] '"$started"
jq -e '.type == "start_session" and .cmd == ["beta-session", "--flag", "two words"]
    and (.env | index("XDG_SESSION_TYPE=wayland")) and (.env | index("XDG_SESSION_DESKTOP=beta"))
    and (.env | index("XDG_CURRENT_DESKTOP=Beta:Test"))' <(tail -1 "$out/greetd.jsonl") >/dev/null
jq -e '. == {"user": "tester", "session": "beta"}' "$state" >/dev/null

# Dead keys compose, as on ABNT2 and US International.
greeter dead
keys -k dead_acute 'a' -k dead_tilde 'o' -k Return
wait_for 'the composed answer' grep -q '"áõ"' "$out/greetd.jsonl"
kill "$greeter_pid"
wait "$greeter_pid" || true

# A click moves the prompt with what was typed to the other output.
greeter click
keys 'abc'
click 1920 360
keys 'def' -k Return
expect_login '["create_session","tester"] ["post_auth_message_response","abcdef"] '"$started"

# Unplugging the output with the prompt moves it, and the draft, to the other one.
greeter unplug
click 1920 360
keys 'abc'
swaymsg -q output "$second" unplug
keys 'def' -k Return
expect_login '["create_session","tester"] ["post_auth_message_response","abcdef"] '"$started"
two_outputs

# With every output gone the draft goes too; the prompt returns with an output.
greeter all-gone
keys 'xyz'
for name in $(outputs); do swaymsg -q output "$name" unplug; done
swaymsg -q create_output
wait_for 'the login on a new output' drawn "$(outputs | head -1)"
keys 'abcdef' -k Return
expect_login '["create_session","tester"] ["post_auth_message_response","abcdef"] '"$started"
two_outputs

# Escape clearing a draft, refusal, a second question, Escape to cancel it, a failed start,
# and a retry, all drawn on the CPU, saving the selection only once a start succeeds.
echo '{"session": "beta"}' >"$state"
touch "$greetd_state/challenge" "$greetd_state/start-fails"
greeter steps SPESHELL_RENDERER=software
keys 'xyz' -k Escape
keys 'wrong' -k Return
keys 'abcdef' -k Return
keys -k Escape
keys 'abcdef' -k Return -s 400 '123' -k Return
wait_for 'the failed start' grep -q '"start_session"' "$out/greetd.jsonl"
sleep 0.5
jq -e '. == {"session": "beta"}' "$state" >/dev/null
keys 'abcdef' -k Return -s 400 '123' -k Return
expect_login "$(printf '%s ' \
    '["create_session","tester"]' '["post_auth_message_response","wrong"]' '["cancel_session"]' \
    '["create_session","tester"]' '["post_auth_message_response","abcdef"]' '["cancel_session"]' \
    '["create_session","tester"]' '["post_auth_message_response","abcdef"]' '["post_auth_message_response","123"]' "$started" '["cancel_session"]' \
    '["create_session","tester"]' '["post_auth_message_response","abcdef"]' '["post_auth_message_response","123"]')$started"
jq -e '. == {"user": "tester", "session": "beta"}' "$state" >/dev/null
rm -f "$greetd_state/challenge"
echo 'greeter: ok'

# ── The packaged launcher, hosting the greeter in Sway ──

host() {
    : >"$out/greetd.jsonl"
    rm -rf /run/greeter
    mkdir -m 700 /run/greeter
    host_start=$(date +%s%N)
    env -u WAYLAND_DISPLAY -u SWAYSOCK GREETD_SOCK=/run/greetd.sock XDG_RUNTIME_DIR=/run/greeter \
        /speshell/greeter/speshell-greeter --host sway >"$out/host-$1.log" 2>&1 &
    host_pid=$!
    wait_for 'the host' compgen -G '/run/greeter/wayland-[0-9]'
    host_socket=$(compgen -G '/run/greeter/wayland-[0-9]' | head -1)
    host_up=$(date +%s%N)
    wait_for 'the hosted login' hosted_drawn
    host_drawn=$(date +%s%N)
}
host_ended() { ! kill -0 "$host_pid" 2>/dev/null; }
hosted_drawn() { WAYLAND_DISPLAY=$host_socket grim "$out/host.png" && busy "$out/host.png"; }

host login
WAYLAND_DISPLAY=$host_socket keys 'abcdef' -k Return
entered=$(date +%s%N)
wait_for 'the host to exit after the login' host_ended
left=$(date +%s%N)
wait "$host_pid" || fail "the host exited with $?"
[[ $(tail -1 "$out/greetd.jsonl" | jq -r .type) == start_session ]]
printf 'host start %d ms, then greeter drawn %d ms; Enter to host exit %d ms\n' \
    $(((host_up - host_start) / 1000000)) $(((host_drawn - host_up) / 1000000)) $(((left - entered) / 1000000)) | tee "$out/timings.txt"

# A crashed greeter takes its host down with it.
host crash
pkill -KILL -f -n 'speshell --greeter'
wait_for 'the host to exit after a crash' host_ended
echo 'host: ok'

# ── The session lock, with logind faked on the system bus ──

echo 'root:abcdef' | chpasswd
python /gate.py logind >"$out/logind.log" 2>&1 &
logind_pid=$!
wait_for logind grep -q ready "$out/logind.log"
system() { busctl --address="$DBUS_SYSTEM_BUS_ADDRESS" "$@"; }
mock() { system call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.DBus.Mock "$@"; }
hint() { system get-property org.freedesktop.login1 /org/freedesktop/login1/session/c1 org.freedesktop.login1.Session LockedHint; }
inhibitors() { system call org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager ListInhibitors | awk '{print $2}'; }
slept() { system get-property org.freedesktop.login1 /org/freedesktop/login1 org.freedesktop.login1.Manager SleptLocked; }
prepare() { mock EmitSignal sssav org.freedesktop.login1.Manager PrepareForSleep b 1 b "$1"; }
# Predicates for wait_for, which runs them again on each try.
inhibited() { [[ $(inhibitors) == "$1" ]]; }
hinted() { [[ $(hint) == "b $1" ]]; }
slept_with() { [[ $(slept) == "$1" ]]; }
shell() { timeout 10 speshell "$@"; }
state_is() { [[ $(shell msg lock get) == "$1" ]]; }
status_has() { [[ $(shell msg lock status) == *"$1"* ]]; }
gate_output() { shell msg lock status | grep -o '[A-Za-z0-9-]*\*' | tr -d '*'; }
other_output() { outputs | grep -vx "$(gate_output)" | head -1; }
x_of() { swaymsg -t get_outputs | jq -r --arg n "$1" '.[] | select(.name == $n) | .rect.x + 640'; }

export XDG_SESSION_ID=c1
mkdir -p /root/.config/speshell
cp /speshell/config.example.ini /root/.config/speshell/config.ini
start_shell() {
    speshell --no-duplicate >"$out/shell-$1.log" 2>&1 &
    shell_pid=$!
    wait_for 'the shell' shell msg lock get
    wait_for 'the inhibitor' inhibited 1
}
start_shell gl

# A repeated request is one lock; only the compositor's confirmation counts as locked.
shell lock >/dev/null
shell lock >/dev/null
wait_for 'the lock' state_is locked
[[ $(hint) == 'b true' ]]
status_has 'confirmed=true, supported=true'
status_has 'retries=0, sleep=none'
# Nothing opens over it, or under it.
for asked in 'dashboard open' dashboard 'panel open clock'; do
    # shellcheck disable=SC2086
    [[ $(shell $asked 2>&1 || true) == *'the session is locked' ]] || fail "$asked opened"
done
# The wallpaper decodes after the lock is confirmed; the screenshot waits for it.
sleep 1.5
grim -o "$(gate_output)" "$out/unlock.png"
# The clock runs on once the field rests, after 30 s idle.
sleep 31
for shot in 1 2; do
    grim -o "$(gate_output)" "$out/clock-$shot.png"
    sleep 1.5
done
python -c '
from PIL import Image, ImageChops
a, b = (Image.open(f"/out/gate/clock-{n}.png").convert("RGB") for n in (1, 2))
assert ImageChops.difference(a, b).getbbox(), "the clock froze"
'
# Without effects its hands still move with the minute.
shell msg mode saver >/dev/null
sleep 1
grim -o "$(gate_output)" "$out/clock-3.png"
sleep $((62 - 10#$(date +%S)))
grim -o "$(gate_output)" "$out/clock-4.png"
python -c '
from PIL import Image, ImageChops
a, b = (Image.open(f"/out/gate/clock-{n}.png").convert("RGB") for n in (3, 4))
assert ImageChops.difference(a, b).getbbox(), "the hands stopped"
'
shell msg mode balanced >/dev/null
# A wrong password keeps the session locked.
keys 'wrong' -k Return
wait_for 'the refusal' status_has 'failures=1'
state_is locked
# Nothing typed reaches the status, and Escape clears it, or the password below would fail.
keys 'hidden-draft'
[[ $(shell msg lock status) != *hidden-draft* ]]
keys -k Escape
# Unplugging the prompt's output moves it, and the draft, to the other one.
two_outputs
gone=$(gate_output)
keys 'abc'
swaymsg -q output "$gone" unplug
keys 'def' -k Return
wait_for 'the unlock' state_is unlocked
[[ $(hint) == 'b false' ]]
two_outputs

# A click moves the prompt with what was typed.
shell lock >/dev/null
wait_for 'the lock' state_is locked
keys 'abc'
click "$(x_of "$(other_output)")" 360
keys 'def' -k Return
wait_for 'the unlock after a click' state_is unlocked

# Sleep the shell asks for waits for the confirmed lock; logind's Unlock opens it, and not
# another client's, sent straight to the shell.
shell msg power sleep >/dev/null
wait_for 'the suspend' slept_with 'ab 1 true'
shell_name=$(system list --json=short | jq -r '.[] | select(.process == "speshell" and (.name | startswith(":"))) | .name')
system emit --destination="$shell_name" /org/freedesktop/login1/session/c1 org.freedesktop.login1.Session Unlock
sleep 0.5
state_is locked
system call org.freedesktop.login1 /org/freedesktop/login1/session/c1 org.freedesktop.login1.Session Unlock
wait_for 'the logind unlock' state_is unlocked

# External sleep: the inhibitor goes once the lock is confirmed and returns on resume.
prepare true
wait_for 'the sleep lock' state_is locked
wait_for 'the released inhibitor' inhibited 0
prepare false
wait_for 'the new inhibitor' inhibited 1
keys 'abcdef' -k Return
wait_for 'the unlock' state_is unlocked

# logind restarting loses the hint; the shell sets it again.
shell lock >/dev/null
wait_for 'the lock' state_is locked
kill "$logind_pid"
wait "$logind_pid" || true
python /gate.py logind >"$out/logind-again.log" 2>&1 &
logind_pid=$!
wait_for 'logind again' grep -q ready "$out/logind-again.log"
wait_for 'the hint again' hinted true
wait_for 'the inhibitor again' inhibited 1
keys 'abcdef' -k Return
wait_for 'the unlock' state_is unlocked

# Another client holds the lock, so the compositor refuses this one.
second() { timeout 10 env SPESHELL_SOCKET=/run/second/ipc.sock "$@"; }
second_locked() { [[ $(second speshell msg lock get) == locked ]]; }
mkdir -m 700 /run/second
env SPESHELL_SOCKET=/run/second/ipc.sock XDG_RUNTIME_DIR=/run/second DBUS_SYSTEM_BUS_ADDRESS=unix:path=/dev/null \
    speshell --no-duplicate >"$out/shell-second.log" 2>&1 &
second_pid=$!
wait_for 'the second shell' second speshell msg lock get
second speshell lock >/dev/null
wait_for 'the second lock' second_locked
# Sleep the shell asks for is abandoned; the refusal is reported and no lock is claimed.
shell msg power sleep >/dev/null
wait_for 'the refused sleep' sh -c 'speshell msg power status | grep -q "Failed(\"The compositor refused"'
status_has 'confirmed=false'
state_is unlocked
# External sleep retries within logind's delay, then lets it go.
prepare true
wait_for 'the sleep hold' status_has 'sleep=held'
sleep 2
[[ $(inhibitors) == 0 ]] || fail 'the inhibitor outlived its delay'
status_has 'sleep=none'
prepare false
wait_for 'the new inhibitor' inhibited 1
# The other locker crashes, leaving the session locked; asking again recovers the lock, and
# the abandoned sleep stays abandoned.
kill -KILL "$second_pid"
wait "$second_pid" 2>/dev/null || true
shell lock >/dev/null
wait_for 'the recovered lock' state_is locked
[[ $(hint) == 'b true' ]]
sleep 1
[[ $(slept) == 'ab 0' ]] || fail "an abandoned sleep ran: $(slept)"
keys 'abcdef' -k Return
wait_for 'the unlock' state_is unlocked

# After a crash while locked it starts locked, and a pinned dashboard comes with the unlock.
dashboard_shows() { swaymsg -t get_workspaces | jq -e 'any(.[]; .rect.width < 1000)' >/dev/null; }
shell dashboard pin >/dev/null
wait_for 'the pinned dashboard' dashboard_shows
shell lock >/dev/null
wait_for 'the lock' state_is locked
kill -KILL "$shell_pid"
wait "$shell_pid" 2>/dev/null || true
start_shell crashed
wait_for 'the lock again' state_is locked
if dashboard_shows; then fail 'the dashboard came while locked'; fi
keys 'abcdef' -k Return
wait_for 'the unlock' state_is unlocked
wait_for 'the dashboard' dashboard_shows
shell dashboard pin >/dev/null
shell msg quit >/dev/null
wait "$shell_pid" || true

# The lock drawn on the CPU, through a removal.
SPESHELL_RENDERER=software start_shell software
shell lock >/dev/null
wait_for 'the lock' state_is locked
grim -o "$(gate_output)" "$out/unlock-software.png"
# Resting after 30 s idle, the first key still types.
sleep 31
grim -o "$(gate_output)" "$out/unlock-resting.png"
python -c '
from PIL import Image, ImageChops
a, b = (Image.open(f"/out/gate/{n}.png").convert("RGB") for n in ("unlock-software", "unlock-resting"))
assert ImageChops.difference(a, b).getbbox(), "the lock never rested"
'
keys 'abc'
swaymsg -q output "$(gate_output)" unplug
keys 'def' -k Return
wait_for 'the unlock' state_is unlocked
shell msg quit >/dev/null
wait "$shell_pid" || true
echo 'lock: ok'
echo 'Gate test passed'
