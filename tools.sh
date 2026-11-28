#!/usr/bin/env bash
# Construire et lancer le maître dans Docker, sans retenir les commandes.
#
#   ./tools.sh up            construit l'image vide et lance le maître
#   ./tools.sh up claude     pareil, avec la commande `claude` (abonnement Claude Pro ou Max)
#   ./tools.sh login         connecte `claude` à votre abonnement, une fois (lien à ouvrir, code à recoller)
#   ./tools.sh up audit      pareil, avec git, bash et python3 : le paquet « audit » (examples/audit)
#                            (ou « up claude » avec TALIXIO_DOCKER=1 et le paquet « docker » : le maître
#                            construit lui-même le conteneur des outils, examples/audit/talixio.docker.toml)
#   ./tools.sh build [claude|audit]   construit seulement
#   ./tools.sh run [claude|audit]     lance seulement (l'image doit exister)
#   ./tools.sh build navigateur   construit l'image des AGENTS qui lisent le web avec un navigateur
#                                 (talixio-navigateur ; pas une image du maître : voir examples/catalogue)
#   ./tools.sh pack tui|list|show <nom>|install <nom>|remove <nom>|verify
#                            les paquets (commandes et rôles) du maître : c'est vous qui les
#                            installez, jamais lui. Pris au prochain « run ».
#   ./tools.sh token         affiche le jeton de l'interface
#   ./tools.sh logs          suit le journal du maître
#   ./tools.sh status        dit si le maître tourne, et où
#   ./tools.sh stop          arrête et retire le conteneur (les données restent)
#   ./tools.sh purge         efface aussi les données (demande confirmation)
#
# Réglages, par l'environnement :
#   TALIXIO_PORT     port sur cette machine (7700)
#   TALIXIO_BIND     adresse d'écoute sur cette machine (127.0.0.1 : cette machine seule)
#   TALIXIO_CONFIG   votre talixio.toml, monté à la place de docker/talixio.toml
#   TALIXIO_TOOLS    un dossier de scripts pour les agents, monté en lecture seule sur /outils
#   TALIXIO_NAME     nom du conteneur (talixio) ; le volume de données est <nom>-data
#   TALIXIO_DOCKER=1 le maître peut lancer ses agents dans d'autres conteneurs (image « claude ») :
#                    il reçoit le socket Docker de cette machine. ATTENTION : qui prend le maître
#                    commande alors Docker, donc cette machine. Voir docs/DESIGN.md, décision 36.
#   TALIXIO_PACKS    dossier des paquets installés, sur cette machine (~/.config/talixio/<nom>-packs)
#   TALIXIO_PACKS_FROM   un dossier de paquets à vous (un sous-dossier par paquet), pour « pack »
#   TALIXIO_OLD_IMAGE=1  lance une image plus ancienne que le dépôt sans s'arrêter (run, pack)
#   TALIXIO_BUILD_ARGS   options de plus pour « docker build » (derrière un mandataire, par exemple)
#   CLAUDE_CODE_OAUTH_TOKEN   facultatif, pour « claude » : le jeton tiré par `claude setup-token`,
#                             à la place de « ./tools.sh login »
#
# Le jeton de l'interface est tiré au hasard une fois et gardé hors du dépôt, fermé aux autres
# comptes. La connexion à l'abonnement est faite par `claude` lui-même, qui la garde dans le volume
# de données, hors de portée des agents ; ce script ne voit ni ne garde aucun jeton d'abonnement.

set -euo pipefail
cd "$(dirname "$0")"

NAME="${TALIXIO_NAME:-talixio}"
PORT="${TALIXIO_PORT:-7700}"
BIND="${TALIXIO_BIND:-127.0.0.1}"
VOLUME="$NAME-data"
TOKEN_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/talixio/$NAME-api-token"
# les paquets installés : sur cette machine, à votre compte ; le maître ne les voit qu'en lecture seule
PACKS="${TALIXIO_PACKS:-${XDG_CONFIG_HOME:-$HOME/.config}/talixio/$NAME-packs}"
# un chemin relatif passerait pour un nom de volume Docker
case "$PACKS" in /*) ;; *) PACKS="$PWD/$PACKS" ;; esac

die() { echo "tools.sh : $*" >&2; exit 1; }

command -v docker >/dev/null || die "docker n'est pas installé"

# L'image a-t-elle la version du dépôt ? Après un « git pull », l'image reste l'ancienne tant
# qu'on ne la reconstruit pas : on le dit, plutôt que de laisser l'ancien exécutable répondre.
# $1 : l'image, $2 : la commande qui la reconstruit. TALIXIO_OLD_IMAGE=1 pour passer outre.
fresh() {
    [ -z "${TALIXIO_OLD_IMAGE:-}" ] || return 0
    local here there
    here="$(sed -n 's/^version = "\(.*\)"$/\1/p' Cargo.toml | head -n 1)"
    there="$(docker run --rm --network none --entrypoint /talixio-agent "$1" --version 2>/dev/null | sed -n 's/^talixio-agent //p' | head -n 1)" || there=""
    [ -n "$here" ] && [ -n "$there" ] || return 0
    [ "$here" = "$there" ] || die "l'image $1 est en version $there, le dépôt en $here : reconstruisez-la avec « $2 » (ou TALIXIO_OLD_IMAGE=1 pour garder l'ancienne)"
}

# « claude » ou rien : quelle image
variant() {
    case "${1:-}" in
        "") IMAGE="talixio-agent"; DOCKERFILE="Dockerfile"; PIDS=256; MEMORY=1g ;;
        claude) IMAGE="talixio-agent:claude"; DOCKERFILE="docker/Dockerfile.claude"; PIDS=512; MEMORY=3g ;;
        # the master and its agents with git, bash and python3: the "audit" pack (examples/audit)
        audit) IMAGE="talixio-agent:audit"; DOCKERFILE="docker/Dockerfile.audit"; PIDS=512; MEMORY=4g ;;
        *) die "image inconnue : « $1 » (rien, « claude » ou « audit »)" ;;
    esac
}

# Le jeton de l'interface : celui de l'environnement s'il y en a un, sinon le nôtre, tiré une fois.
api_token() {
    if [ -n "${TALIXIO_API_TOKEN:-}" ]; then
        return
    fi
    if [ ! -s "$TOKEN_FILE" ]; then
        mkdir -p "$(dirname "$TOKEN_FILE")"
        (umask 077; od -An -N32 -tx1 /dev/urandom | tr -d ' \n' > "$TOKEN_FILE")
    fi
    chmod 600 "$TOKEN_FILE"
    TALIXIO_API_TOKEN="$(cat "$TOKEN_FILE")"
    [ "${#TALIXIO_API_TOKEN}" -eq 64 ] || die "jeton illisible dans $TOKEN_FILE : effacez ce fichier"
}

build() {
    if [ "${1:-}" = navigateur ]; then
        # l'image des agents à navigateur : l'agent (celui de l'image « claude », même version que
        # le maître), Chromium, et les scripts du dossier d'outils ; aucune clé
        build claude
        # les paquets installés entrent dans l'image au même chemin que chez le maître (/packs) :
        # l'agent y vérifie l'empreinte de chaque commande avant de la lancer
        local empty; empty="$(mktemp -d)"
        # shellcheck disable=SC2064  # le chemin est figé maintenant : la variable est locale
        trap "rmdir '$empty' 2>/dev/null || true" EXIT
        local tools="${TALIXIO_TOOLS:-$empty}" packs="$PACKS"
        [ -d "$tools" ] || die "dossier d'outils introuvable : $tools"
        [ -d "$packs" ] || packs="$empty"
        # shellcheck disable=SC2086
        docker build ${TALIXIO_BUILD_ARGS:-} -f docker/Dockerfile.navigateur --build-context "outils=$tools" --build-context "paquets=$packs" -t talixio-navigateur docker
        echo "Image talixio-navigateur construite : à donner à une cible « docker » du maître (examples/catalogue)."
        return
    fi
    variant "${1:-}"
    [ -f web/dist/index.html ] || die "web/dist manque : l'interface construite fait partie du dépôt"
    # shellcheck disable=SC2086  # TALIXIO_BUILD_ARGS : options de plus pour docker build (réseau, mandataire)
    docker build ${TALIXIO_BUILD_ARGS:-} -f "$DOCKERFILE" -t "$IMAGE" .
}

run() {
    variant "${1:-}"
    docker image inspect "$IMAGE" >/dev/null 2>&1 || die "l'image $IMAGE n'existe pas : ./tools.sh build ${1:-}"
    fresh "$IMAGE" "./tools.sh build ${1:-}"
    api_token
    export TALIXIO_API_TOKEN
    # les secrets passent par leur nom : leur valeur n'apparaît pas sur la ligne de commande
    local env=(-e TALIXIO_API_TOKEN)
    if [ "${1:-}" = claude ] && [ -n "${CLAUDE_CODE_OAUTH_TOKEN:-}" ]; then
        env+=(-e CLAUDE_CODE_OAUTH_TOKEN)
    fi
    local config=()
    if [ -n "${TALIXIO_CONFIG:-}" ]; then
        [ -f "$TALIXIO_CONFIG" ] || die "configuration introuvable : $TALIXIO_CONFIG"
        config=(-v "$(cd "$(dirname "$TALIXIO_CONFIG")" && pwd)/$(basename "$TALIXIO_CONFIG"):/config/talixio.toml:ro")
    fi
    if [ -n "${TALIXIO_TOOLS:-}" ]; then
        [ -d "$TALIXIO_TOOLS" ] || die "dossier d'outils introuvable : $TALIXIO_TOOLS"
        # « : » sépare les champs d'un montage : un chemin qui en porte monterait autre chose
        case "$(cd "$TALIXIO_TOOLS" && pwd)" in *:*) die "dossier d'outils refusé : « : » dans son chemin" ;; esac
        # en lecture seule : un agent ne doit pas pouvoir réécrire ce qu'il a le droit de lancer
        config+=(-v "$(cd "$TALIXIO_TOOLS" && pwd):/outils:ro")
    fi
    if [ -d "$PACKS" ]; then
        case "$PACKS" in *:*) die "dossier de paquets refusé : « : » dans son chemin" ;; esac
        # en lecture seule : le maître lance ses paquets, il ne les modifie pas
        config+=(-v "$PACKS:/packs:ro")
    fi
    if [ "$BIND" != 127.0.0.1 ] && [ "$BIND" != localhost ]; then
        echo "Attention : le maître sera joignable depuis $BIND, pas seulement depuis cette machine." >&2
    fi
    local siblings=()
    if [ "${TALIXIO_DOCKER:-}" = 1 ]; then
        [ "${1:-}" = claude ] || die "TALIXIO_DOCKER=1 demande l'image « claude » (l'image ordinaire n'a pas de client Docker)"
        local socket="${TALIXIO_DOCKER_SOCKET:-/var/run/docker.sock}"
        [ -S "$socket" ] || die "socket Docker introuvable : $socket (TALIXIO_DOCKER_SOCKET pour un autre)"
        case "$socket" in *:*) die "socket Docker refusé : « : » dans son chemin" ;; esac
        # un réseau à part : le maître et ses agents s'y joignent, sans passer par la machine
        docker network inspect "$NAME-net" >/dev/null 2>&1 || docker network create "$NAME-net" >/dev/null
        # le compte sans droit du maître n'ouvre le socket que par le groupe qui le détient
        siblings=(--network "$NAME-net" -v "$socket:/var/run/docker.sock" --group-add "$(stat -c %g "$socket")")
        echo "Attention : le maître reçoit le socket Docker ($socket). Qui prend le maître commande Docker, donc cette machine." >&2
    fi
    # un seul maître de ce nom : l'ancien conteneur est remplacé, ses données restent dans le volume ;
    # les conteneurs d'agents de l'ancien partent avec lui (ils n'auraient plus de parent)
    agents_down
    docker rm -f "$NAME" >/dev/null 2>&1 || true
    docker run -d --name "$NAME" --restart unless-stopped \
        -p "$BIND:$PORT:7700" -v "$VOLUME:/data" \
        --cap-drop ALL --security-opt no-new-privileges --pids-limit "$PIDS" --memory "$MEMORY" \
        "${env[@]}" ${config[@]+"${config[@]}"} ${siblings[@]+"${siblings[@]}"} "$IMAGE" >/dev/null
    echo "Le maître tourne : https://$BIND:$PORT"
    echo "(certificat fabriqué par le maître : le navigateur demande confirmation)"
    echo "Jeton de l'interface : ./tools.sh token"
    if [ "${1:-}" = claude ]; then
        [ -n "${CLAUDE_CODE_OAUTH_TOKEN:-}" ] || echo "Connectez votre abonnement, une fois : ./tools.sh login"
        echo "Puis « Fournisseurs », « Claude (abonnement) », « Connecter »."
    fi
}

# Les conteneurs d'agents que ce maître a lancés (TALIXIO_DOCKER=1) : ceux qui sont dans son
# réseau ou qui tiennent son volume. Jamais un conteneur d'un autre nom que « talixio-a-… ».
agents_down() {
    {
        docker ps -aq --filter "network=$NAME-net" --filter "name=^talixio-a-" 2>/dev/null || true
        docker ps -aq --filter "volume=$VOLUME" --filter "name=^talixio-a-" 2>/dev/null || true
    } | sort -u | while read -r id; do docker rm -f "$id" >/dev/null 2>&1 || true; done
}

# Les paquets : la commande `pack` de l'exécutable de l'image, lancée à votre compte sur le dossier
# de cette machine. Le maître n'y est pour rien, et ne reçoit le dossier qu'en lecture seule.
pack() {
    # the `pack` command is the same in every image of the master: take the first one built
    local image="" tag
    for tag in :audit :claude ""; do
        if docker image inspect "talixio-agent$tag" >/dev/null 2>&1; then image="talixio-agent$tag"; break; fi
    done
    [ -n "$image" ] || die "aucune image du maître : ./tools.sh build"
    fresh "$image" "./tools.sh build ${tag#:}"
    case "$PACKS" in *:*) die "dossier de paquets refusé : « : » dans son chemin" ;; esac
    mkdir -p "$PACKS"
    # vos propres paquets : TALIXIO_PACKS_FROM, un dossier avec un sous-dossier par paquet
    local from=()
    if [ -n "${TALIXIO_PACKS_FROM:-}" ]; then
        [ -d "$TALIXIO_PACKS_FROM" ] || die "dossier de paquets introuvable : $TALIXIO_PACKS_FROM"
        case "$(cd "$TALIXIO_PACKS_FROM" && pwd)" in *:*) die "dossier de paquets refusé : « : » dans son chemin" ;; esac
        from=(-v "$(cd "$TALIXIO_PACKS_FROM" && pwd):/from:ro")
        case "${1:-}" in list|show|install|tui) set -- "$@" --from /from ;; esac
    fi
    # l'écran des paquets demande un terminal
    local tty=()
    [ "${1:-}" = tui ] && tty=(-it -e "TERM=${TERM:-xterm}")
    docker run --rm ${tty[@]+"${tty[@]}"} --network none --cap-drop ALL --security-opt no-new-privileges --user "$(id -u):$(id -g)" \
        -v "$PACKS:/packs" ${from[@]+"${from[@]}"} -e TALIXIO_PACKS=/packs --entrypoint /talixio-agent "$image" pack "$@"
    case "${1:-}" in
        install|remove|tui) echo "Avec tools.sh : le dossier est sur cette machine, $PACKS (dans le maître : /packs, en lecture seule). À prendre en compte : ./tools.sh run [claude] (et ./tools.sh build navigateur si vos agents tournent en conteneur)." ;;
    esac
}

case "${1:-}" in
    build) build "${2:-}" ;;
    pack) shift; pack "$@" ;;
    run) run "${2:-}" ;;
    up) build "${2:-}"; run "${2:-}" ;;
    token) api_token; echo "$TALIXIO_API_TOKEN" ;;
    login) docker exec -it "$NAME" claude auth login ;;
    logs) docker logs -f "$NAME" ;;
    status) docker ps -a --filter "name=^$NAME\$" --format '{{.Names}} : {{.Status}} ({{.Image}}, {{.Ports}})' | grep . || echo "$NAME : pas de conteneur" ;;
    stop) agents_down; docker rm -f "$NAME" >/dev/null 2>&1 && echo "$NAME arrêté ; ses données restent dans le volume $VOLUME" || echo "$NAME ne tournait pas" ;;
    purge)
        printf "Effacer le conteneur %s ET ses données (volume %s : journal, mémoire, clés saisies) ? [oui/non] " "$NAME" "$VOLUME"
        read -r answer
        [ "$answer" = oui ] || die "rien n'a été effacé"
        agents_down
        docker rm -f "$NAME" >/dev/null 2>&1 || true
        docker network rm "$NAME-net" >/dev/null 2>&1 || true
        docker volume rm "$VOLUME" >/dev/null 2>&1 || true
        rm -f "$TOKEN_FILE"
        # ne pas annoncer ce qui n'est pas fait : un conteneur qui tient encore le volume l'empêche
        if docker volume inspect "$VOLUME" >/dev/null 2>&1; then
            die "le volume $VOLUME n'a pas pu être effacé (un conteneur le tient encore : docker ps -a --filter volume=$VOLUME)"
        fi
        if docker network inspect "$NAME-net" >/dev/null 2>&1; then
            echo "Effacé, sauf le réseau $NAME-net, encore employé (docker network inspect $NAME-net)."
        else
            echo "Effacé."
        fi
        ;;
    *) sed -n '2,37p' "$0" | sed 's/^# \{0,1\}//'; exit 1 ;;
esac
