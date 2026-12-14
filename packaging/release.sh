#!/usr/bin/env bash
# Publish the tested build of this push before changing either AUR recipe.
set -euo pipefail
export GH_REPO="${GITHUB_REPOSITORY:?}"
tag=$(<dist/tag)
assets=(dist/*-bin/*.tar.zst)
sha256sum "${assets[@]}" | sed 's|  dist/[^/]*/|  |' >dist/SHA256SUMS
assets+=(dist/SHA256SUMS)

# Resume an interrupted upload. Published assets stay fixed on retries.
if ! draft=$(gh release view "$tag" --json isDraft --jq .isDraft); then
    gh release create "$tag" "${assets[@]}" --target "$GITHUB_SHA" --title "$tag" --notes "Arch Linux x86_64 packages for $GITHUB_SHA."
elif [[ $draft == true ]]; then
    gh release upload "$tag" "${assets[@]}" --clobber
    gh release edit "$tag" --draft=false --target "$GITHUB_SHA"
fi

if [[ $(gh api "repos/$GH_REPO/commits/$tag" --jq .sha) != "$GITHUB_SHA" ]]; then
    echo "Release tag $tag does not resolve to $GITHUB_SHA" >&2
    exit 1
fi
base="https://github.com/$GH_REPO/releases/download/$tag"
for file in "${assets[@]}"; do
    curl -fsSL --retry 5 --retry-all-errors "$base/${file##*/}" | cmp "$file" -
done
