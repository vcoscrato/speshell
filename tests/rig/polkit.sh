#!/bin/sh
# polkitd on the rig's system bus, for the polkit agent. There is no logind here: sdshim.so
# tells polkitd every process is in session c1, and these files make c1 root's active local
# session. The shell registers for it with XDG_SESSION_ID=c1.
mkdir -p /run/systemd/sessions /run/systemd/users /run/systemd/seats
printf '%s\n' UID=0 USER=root ACTIVE=1 IS_DISPLAY=1 STATE=active REMOTE=0 TYPE=wayland CLASS=user SEAT=seat0 > /run/systemd/sessions/c1
printf '%s\n' NAME=root STATE=active SESSIONS=c1 DISPLAY=c1 > /run/systemd/users/0
export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/run/dbus/system_bus_socket
LD_PRELOAD=/rig/sdshim.so G_MESSAGES_DEBUG=all /usr/lib/polkit-1/polkitd --no-debug > /out/polkitd.log 2>&1 &
for _ in $(seq 50); do
    busctl --system status org.freedesktop.PolicyKit1 > /dev/null 2>&1 && exit 0
    sleep 0.1
done
echo "polkitd did not start; see /out/polkitd.log" >&2
exit 1
