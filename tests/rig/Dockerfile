# The test rig: a headless sway with its own D-Bus session, for what must not run on the live
# desktop. See rig.sh.
FROM archlinux:latest AS sdshim
COPY sdshim.c /sdshim.c
RUN pacman -Syu --noconfirm --needed gcc && gcc -shared -fPIC -O2 -o /sdshim.so /sdshim.c

FROM sdshim AS rigpam
COPY rigpam.c /rigpam.c
RUN gcc -shared -fPIC -O2 -o /rigpam.so /rigpam.c -lpam

FROM archlinux:latest
RUN pacman -Syu --noconfirm --needed sway mesa libglvnd wayland libxkbcommon fontconfig freetype2 \
        noto-fonts grim wtype wl-clipboard adwaita-cursors dbus libnotify jq python python-dbusmock \
    && pacman -Scc --noconfirm \
    && setcap -r /usr/bin/sway
# Sound: PipeWire with its PulseAudio service and WirePlumber, two null speakers and two null
# microphones, pactl to check them; a test MPRIS player (mpris.py) on dbus-python.
RUN pacman -Syu --noconfirm --needed pipewire pipewire-pulse wireplumber libpulse python-dbus python-gobject \
    && pacman -Scc --noconfirm \
    && mkdir -p /etc/pipewire/pipewire.conf.d \
    && printf '%s\n' 'context.objects = [' \
        '  { factory = adapter args = { factory.name = support.null-audio-sink node.name = rig-speakers node.description = "Speakers" media.class = Audio/Sink audio.position = [ FL FR ] priority.session = 1000 } }' \
        '  { factory = adapter args = { factory.name = support.null-audio-sink node.name = rig-headphones node.description = "Headphones" media.class = Audio/Sink audio.position = [ FL FR ] priority.session = 900 } }' \
        '  { factory = adapter args = { factory.name = support.null-audio-sink node.name = rig-mic node.description = "Built-in Microphone" media.class = Audio/Source/Virtual audio.position = [ MONO ] priority.session = 1000 } }' \
        '  { factory = adapter args = { factory.name = support.null-audio-sink node.name = rig-usb-mic node.description = "USB Microphone" media.class = Audio/Source/Virtual audio.position = [ FL FR ] priority.session = 900 } }' \
        ']' > /etc/pipewire/pipewire.conf.d/rig.conf
# Network: netrig stands in, inside the container only, for NetworkManager and BlueZ
# (python-dbusmock), tailscaled's LocalAPI and the rfkill device, and through links for
# nmcli, secret-tool and systemd-run.
COPY netrig.py /usr/local/bin/netrig
RUN chmod +x /usr/local/bin/netrig && for c in nmcli secret-tool systemd-run; do ln -s netrig /usr/local/bin/$c; done
COPY mpris.py /usr/local/bin/mpris
COPY sni.py /usr/local/bin/sni
COPY vptr.py /usr/local/bin/vptr
RUN chmod +x /usr/local/bin/vptr /usr/local/bin/mpris /usr/local/bin/sni
RUN mkdir -p /rig /run/dbus && printf '%s\n' \
        '<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">' \
        '<busconfig>' \
        '  <type>system</type>' \
        '  <listen>unix:path=/run/dbus/system_bus_socket</listen>' \
        '  <policy context="default">' \
        '    <allow send_destination="*" eavesdrop="true"/>' \
        '    <allow eavesdrop="true"/>' \
        '    <allow own="*"/>' \
        '    <allow user="*"/>' \
        '  </policy>' \
        '</busconfig>' > /rig/system-bus.conf \
    && printf '%s\n' \
        'output HEADLESS-1 mode 1920x1080 position 0 0' \
        'default_border none' \
        'seat seat0 hide_cursor 1000' > /rig/sway.conf \
    && printf '%s\n' '#!/bin/sh' \
        'export XDG_RUNTIME_DIR=/run/rig WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1' \
        'export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket' \
        'mkdir -p -m 700 $XDG_RUNTIME_DIR /run/dbus' \
        'dbus-daemon --config-file=/rig/system-bus.conf --fork' \
        'exec dbus-run-session -- sh -c '"'"'echo "$DBUS_SESSION_BUS_ADDRESS" > $XDG_RUNTIME_DIR/bus; /rig/sound.sh; sway -c /rig/sway.conf > /out/sway.log 2>&1'"'"'' > /rig/entry.sh \
    && printf '%s\n' '#!/bin/sh' \
        '(pipewire & sleep 0.3; wireplumber & pipewire-pulse &) > /out/sound.log 2>&1' > /rig/sound.sh \
    && printf '%s\n' '#!/bin/sh' \
        'export XDG_RUNTIME_DIR=/run/rig' \
        'export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket' \
        'export DBUS_SESSION_BUS_ADDRESS=$(cat $XDG_RUNTIME_DIR/bus)' \
        'export WAYLAND_DISPLAY=$(cd $XDG_RUNTIME_DIR && ls wayland-* | grep -v lock | head -1)' \
        'export SWAYSOCK=$(ls $XDG_RUNTIME_DIR/sway-ipc.*.sock 2>/dev/null | head -1)' \
        'exec "$@"' > /rig/env.sh \
    && chmod +x /rig/entry.sh /rig/env.sh /rig/sound.sh
# The lock and polkit: known passwords for root and a test user in wheel (lock: root's, as the
# shell runs as root; polkit: tester's, for pkexec and pkcheck run as tester), polkitd with
# a shim for the session it can't find without logind (polkit.sh starts it), and test actions.
RUN pacman -Syu --noconfirm --needed polkit \
    && pacman -Scc --noconfirm \
    && useradd -m -G wheel tester \
    && printf '%s\n' 'root:rig-root-pw' 'tester:rig-tester-pw' | chpasswd
COPY --from=sdshim /sdshim.so /rig/sdshim.so
COPY polkit.sh /rig/polkit.sh
COPY rig.policy /usr/share/polkit-1/actions/org.speshell.rig.policy
RUN chmod +x /rig/polkit.sh
# Power: python-dbusmock's upower, logind and power-profiles-daemon, and a fake Hyprland.
COPY power.py /usr/local/bin/rigpower
RUN chmod +x /usr/local/bin/rigpower
# Tools & dictation: capture commands, swaybg/foot/pillow/qrencode for test content and typing
# target, and a stub whisper-server in the rig only.
RUN pacman -Syu --noconfirm --needed slurp tesseract tesseract-data-eng zbar wf-recorder \
        hyprpicker xdg-utils swaybg foot qrencode python-pillow \
    && pacman -Scc --noconfirm
COPY whisper_stub.py /usr/local/bin/whisper-server
RUN chmod +x /usr/local/bin/whisper-server

# Display: a fake backlight, logind's SetBrightness and a fake Hyprland that applies monitor
# rules (display.py); headless outputs have no gamma, so gammaspy stands between the shell and
# sway, takes the refusal for a size, and saves the ramps.
COPY display.py /usr/local/bin/rigdisplay
COPY gammaspy.py /usr/local/bin/gammaspy
RUN chmod +x /usr/local/bin/rigdisplay /usr/local/bin/gammaspy

# The login screen: greetd without a VT (greetd.sh starts it on sway), a plain PAM stack with
# rigpam.so asking the account "code" for a code after its password; accounts with a password
# (tester, code), without one (guest), and a service account it must not list; two sessions
# that leave a marker (session.sh) and a hidden one.
RUN pacman -Syu --noconfirm --needed greetd \
    && pacman -Scc --noconfirm \
    && (id greeter > /dev/null 2>&1 || useradd -r -M -d /var/lib/greeter -s /usr/bin/nologin greeter) \
    && usermod -c 'Test User' tester \
    && useradd -m -c 'Guest' guest && passwd -d guest \
    && useradd -m -c 'Code User,Room 2' code && printf '%s\n' 'code:rig-code-pw' | chpasswd \
    && useradd -M -u 1500 -s /usr/bin/nologin -c 'A service' service \
    && install -d -m 0755 /var/lib/speshell /var/lib/speshell/theme \
    && install -d -o greeter -g greeter -m 0755 /var/lib/speshell/greeter \
    && printf '%s\n' 'auth requisite pam_unix.so nullok' 'auth required /rig/rigpam.so' 'account required pam_unix.so' \
        'password required pam_unix.so' 'session required pam_unix.so' > /etc/pam.d/greetd \
    && printf '%s\n' 'auth required pam_permit.so' 'account required pam_permit.so' 'session required pam_permit.so' > /etc/pam.d/greetd-greeter \
    && mkdir -p /usr/share/wayland-sessions \
    && printf '%s\n' '[Desktop Entry]' 'Name=Rig session' 'Exec=/rig/session.sh "one word" %U' 'DesktopNames=Rig;Test;' > /usr/share/wayland-sessions/rig.desktop \
    && printf '%s\n' '[Desktop Entry]' 'Name=Second rig session' 'Exec=/rig/session.sh two' > /usr/share/wayland-sessions/second.desktop \
    && printf '%s\n' '[Desktop Entry]' 'Name=Hidden session' 'Exec=/rig/session.sh hidden' 'NoDisplay=true' > /usr/share/wayland-sessions/hidden.desktop \
    && printf '%s\n' '#!/bin/sh' '{ id -un; echo "$XDG_SESSION_TYPE $XDG_SESSION_DESKTOP $XDG_CURRENT_DESKTOP"; printf "%s|" "$@"; echo; } > "/tmp/session-$(id -un)"' > /rig/session.sh \
    && chmod +x /rig/session.sh
COPY --from=rigpam /rigpam.so /rig/rigpam.so
COPY greetd.sh /rig/greetd.sh
RUN chmod +x /rig/greetd.sh
# The installed login screen's Hyprland: start-hyprland runs greeter/hyprland.lua's start hooks
# under Lua (start-hyprland.lua).
RUN pacman -Syu --noconfirm --needed lua \
    && pacman -Scc --noconfirm \
    && printf '%s\n' '#!/bin/sh' 'exec lua /rig/start-hyprland.lua "$@"' > /usr/local/bin/start-hyprland \
    && chmod +x /usr/local/bin/start-hyprland
COPY start-hyprland.lua /rig/start-hyprland.lua
ENV HOME=/root

# Themes: matugen and gsettings stand-ins that write what they are asked to /out/apps.log, and
# matugen's config, so the palette step runs whole and repaints nothing; with /out/matugen-fail
# there, matugen fails as a bad template would. gsettings names the icon theme /out/icon-theme
# holds.
RUN printf '%s\n' '#!/bin/sh' 'echo "matugen $*" >> /out/apps.log' \
        'if [ -e /out/matugen-fail ]; then printf "\033[1;31merror\033[0m: template wallpaper.css: unknown key\n" >&2; exit 1; fi' > /usr/local/bin/matugen \
    && printf '%s\n' '#!/bin/sh' 'echo "gsettings $*" >> /out/apps.log' \
        'if [ "$1 $3" = "get icon-theme" ] && [ -s /out/icon-theme ]; then cat /out/icon-theme; fi' > /usr/local/bin/gsettings \
    && chmod +x /usr/local/bin/matugen /usr/local/bin/gsettings \
    && mkdir -p /root/.config/matugen && touch /root/.config/matugen/config.toml
# Icons: hicolor, and a test theme inheriting it (Rig) with a status icon, an app icon, and an
# app icon only hicolor has, each a plain shape in a colour of its own.
RUN pacman -Syu --noconfirm --needed hicolor-icon-theme \
    && pacman -Scc --noconfirm \
    && mkdir -p /usr/share/icons/Rig/22x22/status /usr/share/icons/Rig/scalable/apps /usr/share/icons/hicolor/scalable/apps \
    && printf '%s\n' '[Icon Theme]' 'Name=Rig' 'Inherits=hicolor' 'Directories=22x22/status,scalable/apps' '' \
        '[22x22/status]' 'Size=22' 'Type=Fixed' '' '[scalable/apps]' 'Size=48' 'MinSize=16' 'MaxSize=256' 'Type=Scalable' > /usr/share/icons/Rig/index.theme \
    && printf '%s\n' '<svg xmlns="http://www.w3.org/2000/svg" width="22" height="22"><circle cx="11" cy="11" r="9" fill="#e0508a"/></svg>' > /usr/share/icons/Rig/22x22/status/rig-status.svg \
    && printf '%s\n' '<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><rect x="4" y="4" width="40" height="40" rx="8" fill="#3fa7d6"/></svg>' > /usr/share/icons/Rig/scalable/apps/rig-app.svg \
    && printf '%s\n' '<svg xmlns="http://www.w3.org/2000/svg" width="48" height="48"><path d="M24 4 L44 44 L4 44 Z" fill="#f0b429"/></svg>' > /usr/share/icons/hicolor/scalable/apps/rig-hicolor.svg
