#!/usr/bin/env bash
set -euo pipefail
mkdir site
cp dist/*-bin/*-{source,x86_64}.tar.zst site/

# Pages replaces the whole site. Keep the pair still referenced by each AUR
# package, including an unchanged package and any previous failed rollout.
for info in dist/previous/*; do
    [[ -f $info ]] || continue
    url=$(awk '$1=="source"{print $3}' "$info")
    file=${url##*/}
    [[ $url == "https://vcoscrato.github.io/speshell/$file" && $file =~ ^speshell(-system)?-r[0-9]+\.g[0-9a-f]+-[0-9a-f]{16}-x86_64\.tar\.zst$ ]]
    curl -fsSL --retry 3 "$url" -o "site/$file"
    echo "$(awk '$1=="sha256sums"{print $3}' "$info")  site/$file" | sha256sum -c -
    curl -fsSL --retry 3 "${url%-x86_64.tar.zst}-source.tar.zst" -o "site/${file%-x86_64.tar.zst}-source.tar.zst"
done

cd site
sha256sum ./*.tar.zst > SHA256SUMS
{
    echo '<!doctype html><meta charset="utf-8"><title>Speshell for Arch Linux</title>'
    echo '<h1>Speshell for Arch Linux</h1><p>Install with <code>paru -S speshell-bin</code> or just the manager with <code>paru -S speshell-system-bin</code>.</p>'
    echo '<p><a href="https://github.com/vcoscrato/speshell">Project and GPLv3 license</a> · <a href="SHA256SUMS">SHA-256 checksums</a></p>'
    for archive in *-source.tar.zst; do
        name=${archive%-source.tar.zst}
        printf '<p>%s · <a href="%s-x86_64.tar.zst">Binary</a> · <a href="%s">Corresponding source</a></p>\n' "$name" "$name" "$archive"
    done
} > index.html
