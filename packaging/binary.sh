#!/usr/bin/env bash
# Run in Arch with full Git history. A local run builds both packages.
set -euo pipefail
cd "$(dirname "$0")/.."
root=$PWD
git diff --quiet HEAD || { echo "Commit tracked changes before packaging" >&2; exit 1; }
[[ $(git rev-parse --is-shallow-repository) == false && ! -e dist ]] || { echo "Need full history and no dist/" >&2; exit 1; }
# shellcheck source=PKGBUILD
source packaging/PKGBUILD
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
ln -s "$root" "$work/speshell"
tag=$(_revision HEAD)

archive() {
    tar --sort=name --owner=0 --group=0 --numeric-owner --mtime="@$SOURCE_DATE_EPOCH" -I 'zstd -T0 -5' -cf "$@"
}

# Use the metadata and staged files from the same functions as local makepkg.
recipe() {
    head -1 "$root/packaging/PKGBUILD"
    printf 'pkgname=%s\npkgver=%s\npkgrel=%s\n' "${pkgname[0]}" "$pkgver" "$pkgrel"
    printf 'pkgdesc="%s"\nurl="%s"\n' "$pkgdesc" "$url"
    for field in arch license provides conflicts depends optdepends; do
        local -n items=$field
        printf '%s=(\n' "$field"
        printf "  '%s'\n" "${items[@]}"
        echo ')'
    done
    cat <<EOF
options=('!strip' '!debug')
source=('$url/releases/download/$tag/$file')
sha256sums=('$digest')

package() {
  cp -a usr "\$pkgdir/"
}
EOF
}

# Keep makepkg and the manager integration test unprivileged in the CI container.
verify() (
    cd "$out"
    runner=()
    if (( EUID == 0 )); then
        chown -R nobody .
        runner=(runuser -u nobody --)
    fi
    runner+=(env HOME="$PWD")
    "${runner[@]}" makepkg --printsrcinfo > .SRCINFO
    "${runner[@]}" makepkg --nodeps --noconfirm
    bin="pkg/$crate-bin/usr/bin/$crate"
    cmp "src/usr/bin/$crate" "$bin"
    cmp "$root/LICENSE" "pkg/$crate-bin/usr/share/licenses/$crate-bin/LICENSE"
    if [[ $crate == speshell-system ]]; then
        "${runner[@]}" bash -s -- "$bin" < "$root/tests/system.sh"
    else
        test -x pkg/speshell-bin/usr/bin/speshell-greeter
        cmp {src,pkg/speshell-bin}/usr/lib/speshell/libspeshell_recorder.so
        test -f pkg/speshell-bin/usr/share/speshell/greeter/hyprland.lua
        test -f pkg/speshell-bin/usr/share/speshell/greeter/sway.conf
    fi
    rm -r src pkg
)

component() (
    crate=$1; shift
    paths=("$@" Cargo.toml Cargo.lock LICENSE packaging/PKGBUILD packaging/binary.sh)
    if [[ -n ${BEFORE:-} ]] && git cat-file -e "$BEFORE^{commit}" 2>/dev/null &&
       git diff --quiet "$BEFORE" HEAD -- "${paths[@]}"; then
        exit 0
    fi
    # A push can include several commits. The release tags HEAD, but each
    # package keeps the version of the last commit that affected it.
    revision=$(git log --first-parent -1 --format=%H -- "${paths[@]}")
    pkgver=$(_revision "$revision")
    pkgname=("$crate-bin")
    echo "Building $crate $pkgver"
    out="$root/dist/${pkgname[0]}"
    mkdir -p "$out"
    export SPESHELL_REVISION="$pkgver"
    SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$revision")
    export SOURCE_DATE_EPOCH
    _compile "$crate"
    [[ $crate != speshell ]] || _compile speshell-recorder
    cd "$work"
    pkgdir="$work/$crate-root"
    _manager=speshell-system-bin "package_$crate-git"
    name="$crate-$pkgver"
    file="$name-${arch[0]}.tar.zst"
    archive "$out/$file" -C "$pkgdir" usr
    digest=$(sha256sum "$out/$file" | cut -d' ' -f1)
    recipe > "$out/PKGBUILD"
    verify

    # Ship corresponding source and locked crates for offline rebuilds. A
    # manager-only change doesn't need Slint, shaders or the desktop assets.
    mkdir -p "$work/$crate-src/source/.cargo"
    cd "$work/$crate-src"
    if [[ $crate == speshell-system ]]; then
        git -C "$root" archive HEAD system Cargo.lock LICENSE README.md packaging | tar -xf - -C source
        git -C "$root" show HEAD:Cargo.toml | sed -n '/^\[profile.release\]/,$p' | sed 's/^members = .*/members = ["system"]/' >source/Cargo.toml
    else
        git -C "$root" archive HEAD | tar -xf - -C source
    fi
    (
        cd source
        cargo vendor --versioned-dirs vendor > .cargo/config.toml 2>../vendor.log || { tail -20 ../vendor.log >&2; exit 1; }
        printf '\n[env]\nSPESHELL_REVISION = "%s"\n' "$pkgver" >> .cargo/config.toml
        CARGO_HOME="$work/empty" cargo metadata --locked --offline --format-version 1 >/dev/null
    )
    archive "$out/$name-source.tar.zst" source
)

component speshell-system system
component speshell src shell recorder build.rs 'packaging/speshell*'
if [[ -d dist ]]; then
    echo "$tag" >dist/tag
fi
