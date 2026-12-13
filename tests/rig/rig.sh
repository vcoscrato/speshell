#!/bin/bash
# The test rig: Speshell in a headless sway inside Docker, with a D-Bus session of its own, so a
# notification server, a tray watcher, a session lock or a clipboard owner never touches the live
# desktop. Mesa's llvmpipe draws GL; Hyprland-only parts stay off.
#
#   rig.sh build                      the image (speshell-rig)
#   rig.sh start NAME [BINARY] [OUT]  a rig named NAME: BINARY (default $SPESHELL_BIN) at
#                                     /build/speshell, the checkout's shell/ at /speshell
#                                     (SPESHELL_DIR), OUT (default ~/.cache/speshell-explore/rig-NAME)
#                                     at /out; BINARY "installed" starts the image `install` made,
#                                     with the package's /usr/bin/speshell and /usr/share/speshell
#   rig.sh run NAME CMD...            CMD in the rig's session (WAYLAND_DISPLAY, D-Bus set)
#   rig.sh bg NAME CMD...             the same, detached; output in /out/bg.log
#   rig.sh stop NAME
#   rig.sh package [OUT]              the package makepkg builds from this branch's last commit, in a
#                                     fresh archlinux container as a user of its own, into OUT
#                                     (default ~/.cache/speshell-explore/package)
#   rig.sh install SHELL [MANAGER]    install both Arch packages in speshell-rig-installed
#
# RIG_IMAGE names the image (default speshell-rig), so parallel branches can each build their
# own. RIG_ARGS adds docker run arguments, as rigdisplay's (display.py) mounts and capability.
#
# netrig (netrig.py) stands in for NetworkManager, BlueZ, tailscaled and /dev/rfkill inside the
# rig; start it before the shell: docker exec -d NAME /rig/env.sh sh -c 'netrig start > /out/netrig.log 2>&1'
#
# Example: rig.sh start t1 ~/.cache/speshell-explore/target-x/release/speshell
#          rig.sh bg t1 /build/speshell; rig.sh run t1 grim /out/shot.png
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
repo=$(cd "$here/../.." && pwd)
image=${RIG_IMAGE:-speshell-rig}
case ${1:-} in
    build) docker build -t "$image" "$here" ;;
    start)
        name=$2 bin=${3:-${SPESHELL_BIN:-}} out=${4:-$HOME/.cache/speshell-explore/rig-$2}
        mkdir -p "$out"
        if [ "$bin" = installed ]; then
            from=("$image-installed")
        else
            [ -x "$bin" ] || { echo "rig.sh start: no binary at '$bin'" >&2; exit 2; }
            from=(-e SPESHELL_DIR=/speshell -v "$repo/shell:/speshell:ro" -v "$(realpath "$bin"):/build/speshell:ro" "$image")
        fi
        # shellcheck disable=SC2086
        docker run -d --rm --name "$name" --shm-size=512m ${RIG_ARGS:-} -v "$out:/out" "${from[@]}" /rig/entry.sh > /dev/null
        for _ in $(seq 100); do
            docker exec "$name" sh -c 'ls /run/rig/wayland-* > /dev/null 2>&1 && test -s /run/rig/bus' && exit 0
            sleep 0.1
        done
        echo "rig $name: sway did not start; see $out/sway.log" >&2
        docker stop "$name" > /dev/null || true
        exit 1 ;;
    run) name=$2; shift 2; docker exec "$name" /rig/env.sh "$@" ;;
    bg) name=$2; shift 2; docker exec -d "$name" /rig/env.sh sh -c '"$@" > /out/bg.log 2>&1' sh "$@" ;;
    stop) docker stop "$2" > /dev/null ;;
    package)
        out=${2:-$HOME/.cache/speshell-explore/package}
        mkdir -p "$out"
        docker run --rm -e BRANCH="$(git -C "$repo" rev-parse --abbrev-ref HEAD)" \
            -v "$(git -C "$repo" rev-parse --path-format=absolute --git-common-dir):/repo.git:ro" \
            -v "$repo/packaging/PKGBUILD:/PKGBUILD:ro" -v "$here/makepkg.sh:/makepkg.sh:ro" -v "$out:/out" \
            archlinux:latest sh /makepkg.sh ;;
    install)
        package=$(realpath "$2")
        shell=${package##*/}
        manager=${3:-${package%/*}/${shell/#speshell-/speshell-system-}}
        mkdir -p "$HOME/.cache/speshell-explore"
        context=$(mktemp -d "$HOME/.cache/speshell-explore/install.XXXXXX")
        trap 'rm -r "$context"' EXIT
        cp "$package" "$manager" "$context/"
        printf 'FROM %s\nCOPY *.pkg.tar.* /tmp/\nRUN pacman -Sy --noconfirm && pacman -U --noconfirm /tmp/*.pkg.tar.* && rm /tmp/*.pkg.tar.*\n' \
            "$image" | docker build -t "$image-installed" -f - "$context" ;;
    *) sed -n '2,27p' "$0"; exit 2 ;;
esac
