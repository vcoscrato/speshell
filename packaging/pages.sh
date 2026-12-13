#!/usr/bin/env bash
# Pages replaces the whole site. Keep the version still named by the AUR,
# even if a previous deployment succeeded but its AUR push failed.
set -euo pipefail
site=site
mkdir "$site"
cp dist/speshell-r*.tar.zst "$site/"
current=$(awk '$1 == "source" {print $3}' dist/.SRCINFO)
base=${current%/*}
git clone --depth=1 https://aur.archlinux.org/speshell-bin.git aur
if [[ -f aur/.SRCINFO ]]; then
    previous=$(awk '$1 == "source" {print $3}' aur/.SRCINFO)
    digest=$(awk '$1 == "sha256sums" {print $3}' aur/.SRCINFO)
    if [[ $previous != "$current" ]]; then
        file=${previous##*/}
        [[ $previous == "$base/$file" && $file =~ ^speshell-r[0-9]+\.g[0-9a-f]+-[0-9a-f]{16}-x86_64\.tar\.zst$ ]]
        [[ $digest =~ ^[0-9a-f]{64}$ ]]
        curl -fsSL --retry 3 "$previous" -o "$site/$file"
        echo "$digest  $site/$file" | sha256sum -c -
        source_file="${file%-x86_64.tar.zst}-source.tar.zst"
        curl -fsSL --retry 3 "$base/$source_file" -o "$site/$source_file"
    fi
fi

cd "$site"
sha256sum ./*.tar.zst > SHA256SUMS
{
    echo '<!doctype html><meta charset="utf-8"><title>Speshell for Arch Linux</title>'
    echo '<h1>Speshell for Arch Linux</h1><p>Install with <code>paru -S speshell-bin</code>.</p>'
    echo '<p><a href="https://github.com/vcoscrato/speshell">Project and GPLv3 license</a> · <a href="SHA256SUMS">SHA-256 checksums</a></p>'
    for archive in *-source.tar.zst; do
        name=${archive%-source.tar.zst}
        printf '<p>%s · <a href="%s-x86_64.tar.zst">Binary</a> · <a href="%s">Corresponding source</a></p>\n' "$name" "$name" "$archive"
    done
} > index.html
