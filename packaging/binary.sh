#!/usr/bin/env bash
# Build both downloads from a clean, full checkout on x86_64 Arch.
set -euo pipefail
root=$(cd "$(dirname "$0")/.." && pwd -P)
cd "$root"
git diff --quiet HEAD || { echo "Commit tracked changes before packaging" >&2; exit 1; }
[[ $(git rev-parse --is-shallow-repository) == false ]] || { echo "Fetch full history for pkgver" >&2; exit 1; }
# shellcheck source=PKGBUILD
source packaging/PKGBUILD
out=$(realpath -m "${1:-dist}")
mkdir "$out"
srcdir=$(mktemp -d)
trap 'rm -rf "$srcdir"' EXIT
ln -s "$root" "$srcdir/speshell"
stage="$srcdir/root"
export CARGO_TARGET_DIR="$root/target"
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct)
export SOURCE_DATE_EPOCH
cd "$srcdir"
pkgver=$(pkgver)
(prepare)
(build)
pkgdir="$stage/desktop"
pkgname=(speshell-bin)
(package_speshell-git)
pkgdir="$stage/manager"
pkgname=(speshell-system-bin)
(package_speshell-system-git)

archive() {
    tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" \
        -I 'zstd -T0 -5' -cf "$@"
}

# A retry on a newer Arch toolchain may produce different bytes at the same commit.
archive binary.tar.zst -C "$stage" desktop manager
digest=$(sha256sum binary.tar.zst)
digest=${digest%% *}
name="speshell-$pkgver-${digest:0:16}"
mv binary.tar.zst "$out/$name-${arch[0]}.tar.zst"

# Bundle the exact build scripts, source and locked dependencies for offline builds.
mkdir -p source/.cargo
git -C "$root" archive HEAD | tar -xf - -C source
(
    cd source
    cargo vendor --locked --versioned-dirs vendor > .cargo/config.toml
    printf '\n[env]\nSPESHELL_REVISION = "%s"\n' "$pkgver" >> .cargo/config.toml
    CARGO_HOME="$srcdir/empty" cargo metadata --locked --offline --format-version 1 > /dev/null
)
archive "$out/$name-source.tar.zst" source

# Keep both packages' metadata identical. Only the source package needs Cargo.
{
    sed -e '/^source=/,$d' -e '/^makedepends=/d' -e 's/-git/-bin/g' \
        -e "s/^pkgver=.*/pkgver=$pkgver/" -e "s/^options=.*/options=('!strip' '!debug')/" "$root/packaging/PKGBUILD"
    printf "source=('https://vcoscrato.github.io/speshell/%s-%s.tar.zst')\n" "$name" "${arch[0]}"
    printf "sha256sums=('%s')\n\n" "$digest"
    # Each split package declares its overrides before entering the source tree.
    for part in desktop manager; do
        fn=package_speshell-git
        if [[ $part == manager ]]; then fn=package_speshell-system-git; fi
        sed -n "/^$fn()/,/^  cd speshell$/ { /cd speshell/!p; }" "$root/packaging/PKGBUILD" | sed 's/-git/-bin/g'
        # shellcheck disable=SC2016 # makepkg expands pkgdir.
        printf '  cp -a %s/usr "$pkgdir/"\n}\n\n' "$part"
    done
} > "$out/PKGBUILD"
