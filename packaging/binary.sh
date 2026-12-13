#!/usr/bin/env bash
# Run in a clean Arch checkout. Reuse the source package's build and install
# functions so both packages own the same files, including the services.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
# shellcheck source=PKGBUILD
source "$root/packaging/PKGBUILD"
pkgname=speshell-bin
pkgver=${1:?usage: binary.sh VERSION OUTPUT [--published]}
[[ $pkgver =~ ^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)$ ]] || { echo "Expected a version like 1.2.3" >&2; exit 2; }
mkdir -p "$2"
out=$(realpath "$2")
archive="speshell-$pkgver-${arch[0]}.tar.zst"

if [[ ${3:-} != --published ]]; then
    srcdir=$(mktemp -d)
    trap 'rm -rf "$srcdir"' EXIT
    ln -s "$root" "$srcdir/speshell"
    pkgdir="$srcdir/root"
    export SPESHELL_RELEASE="$pkgver"
    export CARGO_TARGET_DIR="$root/target"
    cd "$srcdir"
    (prepare)
    (build)
    (package)
    tar -C "$pkgdir" --sort=name --owner=0 --group=0 --numeric-owner --mtime="@${SOURCE_DATE_EPOCH:-0}" \
        -I 'zstd -T0 -8' -cf "$out/$archive" usr
fi

# AUR recipes are standalone. Share the metadata block up to the source array,
# leaving Cargo, Git and the VCS version function out of the binary package.
cd "$out"
digest=$(sha256sum "$archive")
{
    sed -e '/^source=/,$d' -e '/^makedepends=/d' -e "s/^pkgname=.*/pkgname=$pkgname/" \
        -e "s/^pkgver=.*/pkgver=$pkgver/" -e "s/^options=.*/options=('!strip' '!debug')/" "$root/packaging/PKGBUILD"
    # shellcheck disable=SC2016 # makepkg expands the URL on the user’s machine.
    echo 'source=("${url}/releases/download/v${pkgver}/speshell-${pkgver}-${CARCH}.tar.zst")'
    printf "sha256sums=('%s')\n\n" "${digest%% *}"
    cat <<'PKG'
package() {
  cp -a usr "$pkgdir/"
}
PKG
} > PKGBUILD
