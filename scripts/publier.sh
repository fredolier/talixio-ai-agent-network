#!/usr/bin/env bash
# Publie la version de la branche de travail, en une commande : contrôles, `main` (scripts/publier-main.sh), étiquette,
# construction de la version. Le bouton « publish » d'Actions (.github/workflows/publish.yml) lance ce même script après
# les tests ; à la main, depuis un clone à jour de la branche de travail : scripts/publier.sh
# Peut être relancé : ce qui est déjà fait est sauté. Ne force jamais une poussée, ne déplace jamais une étiquette.
# Ce script ne va jamais sur `main`.
#   --essai     tous les contrôles et le commit de `main` en local, sans rien pousser
set -euo pipefail
essai=0
case "${1:-}" in "") ;; --essai) essai=1 ;; *) echo "usage : $0 [--essai]" >&2; exit 2 ;; esac
cd "$(dirname "$0")/.."
die() { printf 'ARRÊT : %s\n' "$*" >&2; exit 1; }
version_de() { sed -n 's/^version = "\([0-9][0-9.]*\)"$/\1/p' | sed -n 1p; }

[ -z "$(git status --porcelain)" ] || die "arbre de travail non propre"
[ -f docs/SPEC.md ] || die "à lancer depuis la branche de travail (docs/SPEC.md n'est pas là)"
branche="$(git rev-parse --abbrev-ref HEAD)"
[ "$branche" != main ] || die "à lancer depuis la branche de travail, pas depuis main"
git fetch -q origin main "$branche" --tags
[ "$(git rev-parse HEAD)" = "$(git rev-parse "origin/$branche")" ] || die "ce clone n'est pas à jour avec origin/$branche"

version="$(version_de < Cargo.toml)"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "version illisible dans Cargo.toml"
[ "$(version_de < releases.toml)" = "$version" ] || die "releases.toml ne commence pas par $version : la note de version manque"
avant="$(git show origin/main:Cargo.toml | version_de)"
echo "version à publier : $version (main en est à $avant)"

git branch -q -f main origin/main
scripts/publier-main.sh "v$version"
if [ "$(git rev-parse main)" != "$(git rev-parse origin/main)" ]; then
    # du code nouveau sous une version déjà publiée, ou plus ancienne : la construction refuserait l'étiquette
    [ "$avant" != "$version" ] && [ "$(printf '%s\n%s\n' "$avant" "$version" | sort -V | sed -n 1p)" = "$avant" ] \
        || die "main porte déjà la $avant avec un autre contenu : montez la version (Cargo.toml, releases.toml)"
fi
[ "$(git show main:Cargo.toml | version_de)" = "$version" ] || die "main ne porte pas la $version"
if git cat-file -e main:docs/SPEC.md 2>/dev/null || git cat-file -e main:CLAUDE.md 2>/dev/null; then die "un document interne est sur main"; fi
etiquette="$(git rev-parse -q --verify "refs/tags/v$version^{commit}" || true)"
[ -z "$etiquette" ] || [ "$etiquette" = "$(git rev-parse main)" ] || die "l'étiquette v$version existe déjà sur un autre commit"

if [ "$essai" = 1 ]; then echo "essai : tout est bon, rien n'est poussé"; exit 0; fi
git push origin refs/heads/main:refs/heads/main
if [ -z "$etiquette" ]; then
    git tag "v$version" main
    git push origin "refs/tags/v$version"
fi
if [ -n "${GITHUB_ACTIONS:-}" ]; then
    # une étiquette poussée avec le jeton d'Actions ne lance aucune construction : on la demande
    gh api -X POST "repos/$GITHUB_REPOSITORY/actions/workflows/release.yml/dispatches" -f "ref=v$version"
elif [ -n "$etiquette" ]; then
    echo "l'étiquette était déjà posée : si la construction a échoué, la relancer dans Actions → version"
fi
echo "v$version part en construction (15 à 30 minutes) : Actions → version. Puis, sur le maître : sudo fleet-update (ou apt upgrade, si un dépôt a le paquet)"
