#!/usr/bin/env bash
# 版 ($1) が、公開している版 (GitHub Releases にある x.y.z のタグの最新) より古くないかを見る。
# 古くなければ 0、古ければ 1 で終わり、公開している版を標準出力に書く。Releases を読めなければ 2 で止める
# (空のまま進むと、古い版を出してしまう)。gh には GH_TOKEN・GH_REPO を渡す。
# 審査で断られた版を直す release/<版> のブランチからは、main の新しい版より後にタグを打つことがあり、
# 古い版を公開すると apt・AUR・Releases の最新が古い版に戻るため (docs/distribution.md「Linux の配るバージョン」)。
# Pages の Packages はキャッシュで古い版が返ることがあるので、公開するときにだけ作る Releases から読む。
set -euo pipefail

version=$1
# 版は x.y.z の形に限る (scripts/msix.mjs も同じ)。sort -V は 1.2.3-rc.1 を 1.2.3 より新しいとみなすため
if [[ ! "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]; then
  echo "::error::The version $version is not in the x.y.z form" >&2
  exit 2
fi
tags=$(gh release list --exclude-drafts --limit 1000 --json tagName --jq '.[].tagName') || exit 2
published=$(grep -E '^v[0-9]+\.[0-9]+\.[0-9]+$' <<< "$tags" | sed 's/^v//' | sort -V | tail -n 1 || true)
if [[ -n "$published" && "$(printf '%s\n' "$version" "$published" | sort -V | tail -n 1)" != "$version" ]]; then
  echo "$published"
  exit 1
fi
