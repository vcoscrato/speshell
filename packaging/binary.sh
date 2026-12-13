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
source=('https://vcoscrato.github.io/speshell/$file')
sha256sums=('$digest')

package() {
  cp -a usr "\$pkgdir/"
}
EOF
}

# Keep makepkg and the manager integration test unprivileged in the CI container.
verify() (
    cd "$out"
    cp "$root/tests/rig/system.sh" .
    if (( EUID == 0 )); then
        chown -R nobody .
        runner=(runuser -u nobody --)
    else
        runner=()
    fi
    "${runner[@]}" env HOME="$PWD" bash -ec '
        makepkg --printsrcinfo > .SRCINFO
        makepkg --nodeps --noconfirm
        cmp "src/usr/bin/$1" "pkg/$1-bin/usr/bin/$1"
        if [[ $1 == speshell-system ]]; then
            bash system.sh pkg/speshell-system-bin/usr/bin/speshell-system
        else
            test -x pkg/speshell-bin/usr/bin/speshell-greeter
        fi
    ' bash "$crate"
    cmp "$root/LICENSE" "pkg/$crate-bin/usr/share/licenses/$crate-bin/LICENSE"
    rm -r src pkg system.sh
)

component() (
    crate=$1; shift
    paths=("$@" Cargo.toml Cargo.lock LICENSE packaging/PKGBUILD packaging/binary.sh)
    revision=$(git log --first-parent -1 --format=%H -- "${paths[@]}")
    pkgver="r$(git rev-list --count "$revision").g$(git rev-parse --short=7 "$revision")"
    pkgname=("$crate-bin")
    if [[ ${GITHUB_REF:-} == refs/heads/main ]]; then
        # Compare to the live recipe so a failed or superseded run is retried.
        git clone -q --depth=1 "https://aur.archlinux.org/${pkgname[0]}.git" "$work/${pkgname[0]}"
        info="$work/${pkgname[0]}/.SRCINFO"
        if [[ -f $info ]]; then
            published=$(awk '$1=="pkgver"{print $3}' "$info")
            [[ $(vercmp "$pkgver" "$published") == 1 ]] || exit 0
        fi
    elif [[ -n ${BEFORE:-} ]] && git cat-file -e "$BEFORE^{commit}" 2>/dev/null &&
         git diff --quiet "$BEFORE" HEAD -- "${paths[@]}"; then
        exit 0
    fi

    echo "Building $crate $pkgver"
    out="$root/dist/${pkgname[0]}"
    mkdir -p "$out"
    export SPESHELL_REVISION="$pkgver"
    SOURCE_DATE_EPOCH=$(git log -1 --format=%ct "$revision")
    _compile "$crate"
    cd "$work"
    pkgdir="$work/$crate-root"
    "package_$crate-git"
    archive "$out/binary.tar.zst" -C "$pkgdir" usr
    digest=$(sha256sum "$out/binary.tar.zst")
    digest=${digest%% *}
    name="$crate-$pkgver-${digest:0:16}"
    file="$name-x86_64.tar.zst"
    mv "$out/binary.tar.zst" "$out/$file"
    recipe > "$out/PKGBUILD"
    verify

    # Ship corresponding source and locked crates for offline rebuilds. A
    # manager-only change doesn't need Slint, shaders or the desktop assets.
    mkdir -p "$work/$crate-src/source/.cargo"
    cd "$work/$crate-src"
    if [[ $crate == speshell-system ]]; then
        git -C "$root" archive "$revision" system Cargo.lock LICENSE docs/system.md packaging | tar -xf - -C source
        git -C "$root" show "$revision:Cargo.toml" | sed -n '/^\[profile.release\]/,$p' >source/Cargo.toml
    else
        git -C "$root" archive "$revision" | tar -xf - -C source
    fi
    (
        cd source
        cargo vendor --versioned-dirs vendor > .cargo/config.toml 2>../vendor.log || { tail -20 ../vendor.log >&2; exit 1; }
        printf '\n[env]\nSPESHELL_REVISION = "%s"\n' "$pkgver" >> .cargo/config.toml
        CARGO_HOME="$work/empty" cargo metadata --locked --offline --format-version 1 >/dev/null
    )
    archive "$out/$name-source.tar.zst" source
)

component speshell-system system docs/system.md
component speshell src shell build.rs README.md 'packaging/speshell*'

# Pages replaces the entire site. Preserve the archives named by both live recipes.
if [[ -d dist ]]; then
    for info in "$work"/*-bin/.SRCINFO; do
        [[ -f $info ]] || continue
        mkdir -p dist/previous
        cp "$info" "dist/previous/$(basename "$(dirname "$info")")"
    done
fi
