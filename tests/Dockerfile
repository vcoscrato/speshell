FROM archlinux:latest AS desktop
RUN pacman -Syu --noconfirm --needed sway mesa noto-fonts grim foot wtype wl-clipboard \
        libnotify dbus jq python-dbusmock python-pillow \
        gst-plugins-base gst-plugins-good gst-plugins-bad-libs gst-plugins-ugly ffmpeg \
    && pacman -Scc --noconfirm && setcap -r /usr/bin/sway
ENV HOME=/root XDG_RUNTIME_DIR=/run/desktop SPESHELL_DIR=/speshell \
    WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1
RUN mkdir -m 700 "$XDG_RUNTIME_DIR"
COPY common.sh smoke.sh dashboard.sh click.py fixtures.py gate.sh gate.py /
ENTRYPOINT ["dbus-run-session", "--", "/smoke.sh"]

FROM desktop AS benchmark
RUN pacman -Syu --noconfirm --needed quickshell qt6-shadertools just procps-ng networkmanager pipewire \
    && pacman -Scc --noconfirm
ENV WAYLAND_DEBUG=server

FROM desktop AS smoke
