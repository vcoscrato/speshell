#!/bin/sh
# Five minutes on battery: Speshell's memory, whether the NVIDIA GPU stays suspended, and the
# battery's draw, idle, with the launcher open, and with the theme's effects playing. Unplug the
# laptop, leave it untouched with the screen on, and run:
#
#   tests/laptop-check.sh [path/to/speshell]
#
# The session's Speshell (speshell.service) is measured first. Then it stops, and the binary
# given (the installed /usr/bin/speshell by default, or a checkout's build, with the installed
# themes and icons) runs on a socket of its own; the unit starts again at the end, also on
# Ctrl+C. PHASE sets the seconds of each idle phase (60). The summary is printed and saved to
# ~/speshell-laptop-check-DATE.txt.
set -eu

bin=$(realpath "${1:-/usr/bin/speshell}")
phase=${PHASE:-60}
short=$((phase / 3))
out="$HOME/speshell-laptop-check-$(date +%Y%m%d-%H%M).txt"
socket="${XDG_RUNTIME_DIR:?}/speshell/laptop-check.sock"
[ -x "$bin" ] || { echo "no speshell at $bin" >&2; exit 1; }

battery=$(for b in /sys/class/power_supply/BAT*; do [ -d "$b" ] && echo "$b"; done | head -n 1)
nvidia=""
for d in /sys/bus/pci/devices/*; do
    if [ "$(cat "$d/vendor")" = 0x10de ] && case $(cat "$d/class") in 0x03*) true ;; *) false ;; esac; then
        nvidia=$d
    fi
done

# Battery draw in mW, from power_now or current_now x voltage_now.
draw() {
    if [ -z "$battery" ]; then
        echo 0
    elif [ -r "$battery/power_now" ]; then
        echo $(($(cat "$battery/power_now") / 1000))
    else
        echo $(($(cat "$battery/current_now") * $(cat "$battery/voltage_now") / 1000000000))
    fi
}

dgpu() {
    if [ -n "$nvidia" ]; then cat "$nvidia/power/runtime_status"; else echo none; fi
}

pss() {
    if [ -n "$1" ] && [ -r "/proc/$1/smaps_rollup" ]; then
        awk '/^Pss:/ { print int($2 / 1024) }' "/proc/$1/smaps_rollup"
    else
        echo -
    fi
}

# Samples SECONDS every 2 s and prints one row: mean draw, NVIDIA's states, PSS at the end.
measure() {
    name=$1 seconds=$2 pid=$3
    sum=0 n=0 states=""
    end=$(($(date +%s) + seconds))
    while [ "$(date +%s)" -lt "$end" ]; do
        sum=$((sum + $(draw)))
        n=$((n + 1))
        state=$(dgpu)
        case " $states " in *" $state "*) ;; *) states="$states $state" ;; esac
        sleep 2
    done
    printf '%-34s %8s mW   nvidia:%-18s %6s MB\n' "$name" $((sum / n)) "$states" "$(pss "$pid")" | tee -a "$out"
}

shell() {
    SPESHELL_SOCKET=$socket "$bin" msg "$@" >/dev/null
}

restore() {
    if [ -n "${shell_pid:-}" ]; then
        shell quit 2>/dev/null || kill "$shell_pid" 2>/dev/null || true
    fi
    systemctl --user start speshell.service
}
trap restore EXIT
trap 'exit 1' INT TERM

{
    echo "Speshell laptop check, $(date)"
    echo "battery: ${battery:-none} ($(cat "$battery/status" 2>/dev/null || echo unknown)), nvidia: ${nvidia:-none}"
    echo "kernel $(uname -r), $(grep -m1 'model name' /proc/cpuinfo | cut -d: -f2)"
    echo
} | tee "$out"
case $(cat "$battery/status" 2>/dev/null) in
    Discharging) ;;
    *) echo "warning: not on battery; the draw column means little" | tee -a "$out" ;;
esac

unit_pid=$(systemctl --user show -p MainPID --value speshell.service)
measure "speshell.service idle" "$phase" "$unit_pid"
speshell launcher open
measure "speshell.service launcher open" "$short" "$unit_pid"
speshell launcher close

systemctl --user stop speshell.service
measure "no shell" "$short" ""

start_shell() {
    env SPESHELL_DIR="${SPESHELL_DIR:-/usr/share/speshell}" SPESHELL_SOCKET="$socket" SPESHELL_RENDERER=gl "$@" "$bin" 2>>"$out.log" &
    shell_pid=$!
    sleep 3
}
stop_shell() {
    shell quit
    wait "$shell_pid" 2>/dev/null || true
    shell_pid=""
}

start_shell
measure "$bin idle" "$phase" "$shell_pid"
shell launcher open
measure "$bin launcher open" "$short" "$shell_pid"
shell launcher close
grep -o '/usr/lib/lib\(EGL_[a-z]*\|nvidia-eglcore\|gallium\)[^ ]*' "/proc/$shell_pid/maps" | sort -u | sed 's/^/loads /' | tee -a "$out"
stop_shell

# A theme with effects; FX_THEME names another.
start_shell SPESHELL_FX="${FX_THEME:-christmas}"
# Effects follow [Power]: with saverOnBattery, none on battery.
SPESHELL_SOCKET=$socket "$bin" msg mode | sed 's/^/power mode: /' | tee -a "$out"
shell launcher open
measure "effects as [Power] has them, launcher open" "$short" "$shell_pid"
shell launcher close
sleep 1
# Balanced picked on battery, as in the Power panel: effects at 30 fps. Only on battery: a
# mode picked on AC is saved to config.ini, as the Power panel does.
if grep -qs '^1$' /sys/class/power_supply/A*/online; then
    echo "skipped balanced: plugged in" | tee -a "$out"
else
    shell mode balanced
    shell launcher open
    measure "effects, balanced, launcher open" "$short" "$shell_pid"
    shell launcher close
    sleep 1
    shell clock
    measure "effects, balanced, clock open" "$short" "$shell_pid"
    shell clock
fi
SPESHELL_SOCKET=$socket "$bin" msg gl | sed 's/^/GL: /' | tee -a "$out"
SPESHELL_SOCKET=$socket "$bin" msg frames | sed 's/^/frames: /' | tee -a "$out"
stop_shell

echo
echo "Saved to $out (and the shell's log beside it)."
