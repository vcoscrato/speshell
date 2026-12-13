#!/usr/bin/env bash
# Called only by the publish steps. The initial SSH clone also creates a new AUR repository.
set -euo pipefail
cd "${1:?expected a directory with PKGBUILD and .SRCINFO}"
name=$(awk '$1 == "pkgbase" {print $3}' .SRCINFO)
version=$(awk '$1 == "pkgver" {print $3}' .SRCINFO)
[[ $name == speshell-git || $name == speshell-bin ]] && [[ -n $version ]] || exit 2
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
(umask 077; printf '%s\n' "${AUR_SSH_PRIVATE_KEY:?Missing AUR deploy key}" > "$work/key")
unset AUR_SSH_PRIVATE_KEY
ssh-keyscan -t ed25519 aur.archlinux.org > "$work/hosts"
# AUR's published Ed25519 fingerprint.
[[ $(ssh-keygen -lf "$work/hosts" | awk '{print $2}') == SHA256:RFzBCUItH9LZS0cKB5UE6ceAYhBD5C8GeOBip8Z11+4 ]]
export GIT_SSH_COMMAND="ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile=$work/hosts -o IdentitiesOnly=yes -i $work/key"
git clone "ssh://aur@aur.archlinux.org/$name.git" "$work/aur"
if [[ $name == speshell-bin && -f $work/aur/.SRCINFO ]]; then
    old=$(awk '$1 == "pkgver" {print $3}' "$work/aur/.SRCINFO")
    if [[ $(vercmp "$version" "$old") == -1 ]]; then
        echo "Refusing to replace $old with $version" >&2
        exit 1
    fi
fi
cp PKGBUILD .SRCINFO "$work/aur/"
cd "$work/aur"
git add PKGBUILD .SRCINFO
if git diff --cached --quiet; then exit 0; fi
git -c user.name="Victor Coscrato" -c user.email="vcoscrato@users.noreply.github.com" commit -m "Update to $version"
git push origin HEAD:master
