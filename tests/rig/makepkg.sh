#!/bin/sh
# Builds the package as makepkg would for a user, from BRANCH's last commit in the repository at
# /repo.git, in a fresh archlinux container (rig.sh package): its depends and base-devel
# installed as root, then makepkg run by a user of its own, the package left in /out.
set -eu
depends=$(sed -n '/^depends=(/,/^)/p' /PKGBUILD | grep -o "'[^']*'" | tr -d "'")
makedepends=$(sed -n "s/^makedepends=(\(.*\))/\1/p" /PKGBUILD | tr -d "'")
# shellcheck disable=SC2086 # One word a package.
pacman -Syu --noconfirm --needed base-devel $depends $makedepends > /dev/null
useradd -m builder
chown builder /out
su builder -c "set -e
    mkdir ~/build
    sed 's|^source=.*|source=(\"speshell::git+file:///repo.git#branch=$BRANCH\")|' /PKGBUILD > ~/build/PKGBUILD
    cd ~/build
    PKGDEST=/out makepkg --noconfirm"
ls -l /out
