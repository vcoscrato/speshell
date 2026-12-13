#!/usr/bin/env bash
# Called only by the publish steps. The initial SSH clone also creates a new AUR repository.
set -euo pipefail
base=https://vcoscrato.github.io/speshell
for archive in dist/*-bin/*-{source,x86_64}.tar.zst; do
    curl -fsSL --retry 5 --retry-all-errors "$base/${archive##*/}" | cmp "$archive" -
done

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(umask 077; printf '%s\n' "${AUR_SSH_PRIVATE_KEY:?Missing AUR deploy key}" > "$work/key")
unset AUR_SSH_PRIVATE_KEY
ssh-keyscan -t ed25519 aur.archlinux.org > "$work/hosts"
# AUR's published Ed25519 fingerprint.
[[ $(ssh-keygen -lf "$work/hosts" | awk '{print $2}') == SHA256:RFzBCUItH9LZS0cKB5UE6ceAYhBD5C8GeOBip8Z11+4 ]]
export GIT_SSH_COMMAND="ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$work/hosts -o IdentitiesOnly=yes -i $work/key"
# The shell depends on the manager. Publish that recipe first on initial setup.
for name in speshell-system-bin speshell-bin; do
    [[ -d dist/$name ]] || continue
    git clone "ssh://aur@aur.archlinux.org/$name.git" "$work/$name"
    version=$(awk '$1 == "pkgver" {print $3}' "dist/$name/.SRCINFO")
    if [[ -f $work/$name/.SRCINFO ]]; then
        old=$(awk '$1 == "pkgver" {print $3}' "$work/$name/.SRCINFO")
        [[ $(vercmp "$version" "$old") == 1 ]] || continue
    fi
    cp "dist/$name"/{PKGBUILD,.SRCINFO} "$work/$name/"
    git -C "$work/$name" add PKGBUILD .SRCINFO
    git -C "$work/$name" -c user.name="Victor Coscrato" -c user.email="vcoscrato@users.noreply.github.com" commit -m "Update to $version"
    git -C "$work/$name" push origin HEAD:master
done
