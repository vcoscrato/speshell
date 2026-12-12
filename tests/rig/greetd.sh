#!/bin/sh
# greetd on the rig's sway, for the login screen's tests, as the greeter user let onto sway's
# socket, its output in /run/greeter/log: GREETER (default `/build/speshell --greeter`, the
# binary's login screen) as greetd's command, or with GREETER=speshell-greeter the installed
# package's, whose Hyprland the rig's start-hyprland stands in for. Sessions leave a marker in
# /tmp (session.sh); greetd's own output goes to /out/greetd.log.
for socket in /run/rig/wayland-*; do
    case $socket in *.lock) ;; *) display=$socket ;; esac
done
chmod 711 /run/rig
chmod 666 "$display"
install -d -o greeter -g greeter -m 700 /run/greeter
cat > /run/greetd.toml <<EOF
[terminal]
vt = "none"

[default_session]
command = "sh -c 'exec env WAYLAND_DISPLAY=$display XDG_RUNTIME_DIR=/run/greeter ${SPESHELL_DIR:+SPESHELL_DIR=$SPESHELL_DIR} DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket ${GREETER_ENV:-} ${GREETER:-/build/speshell --greeter} >> /run/greeter/log 2>&1'"
user = "greeter"
EOF
exec greetd --config /run/greetd.toml > /out/greetd.log 2>&1
