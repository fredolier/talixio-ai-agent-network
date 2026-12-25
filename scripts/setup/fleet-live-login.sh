#!/usr/bin/env bash
# Signs Claude Code in, once for all projects, for the live sessions of the pack `code` (those you follow and talk to from
# the Claude app). Run it yourself, as root, in a terminal of the machine that runs the code sessions, after the
# session image was built (code-image):
#
#   sudo bash fleet-live-login.sh                 # opens Claude Code as a session will
#   sudo bash fleet-live-login.sh --forget        # removes that sign-in from this machine
#   sudo bash fleet-live-login.sh --forget demo   # removes what the open sessions of the project "demo" remember
#
# Claude Code asks its own questions: the colours, your sign-in (it prints an address to open in your browser), whether
# you trust the work folder, whether it may act without asking (the container is disposable and closed), and Remote
# Control. Your answers stay in a Docker volume of this machine, which every live session shares; the master never sees
# them. Then find "Fleet: sign-in" in the Claude app, tab Code: if you can write to it there, it works. Type /exit to end.
# Run this again when a session says that the sign-in has ended.
set -euo pipefail
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }

# the names packs/code/open.sh gives them
volume=talixio-code-login
at=/home/agent/.signin
account=talixio-code-account   # no session mounts it: its label says whose sign-in this is
forget=0
[ "${1:-}" != --forget ] || { forget=1; shift; }
project="${1:-}"
[ $# -le 1 ] && [[ "$project" =~ ^([a-z0-9][a-z0-9_-]{0,39})?$ ]] || die "usage: fleet-live-login.sh   or   fleet-live-login.sh --forget [<project>]"
command -v docker >/dev/null && docker info >/dev/null 2>&1 || die "Docker does not answer: run this as root on the machine that runs the code sessions"

drop() {   # drop <volume>: with the ended sessions that still hold it
    docker volume inspect "$1" >/dev/null 2>&1 || return 0
    [ -z "$(docker ps --quiet --filter volume="$1")" ] || die "a session that uses it runs: end it first"
    docker ps --all --quiet --filter volume="$1" | xargs -r docker rm >/dev/null
    docker volume rm "$1" >/dev/null
    echo "removed: $1"
}

if [ "$forget" = 1 ] && [ -n "$project" ]; then
    # its first companion's memory has the name its sign-in had
    for v in "$volume-$project" $(docker volume ls --quiet --filter name="talixio-code-memory-$project." | grep -F "talixio-code-memory-$project." || true); do drop "$v"; done
    echo "ok: the next open session of $project starts without a memory."
    exit 0
fi
if [ "$forget" = 1 ]; then
    drop "$volume"
    drop "$account"
    echo "ok: the sign-in is no longer on this machine."
    echo "To make it worthless anywhere it could have been copied, sign out Claude Code at https://claude.ai/settings/account too."
    exit 0
fi

[ -t 0 ] && [ -t 1 ] || die "run this in a terminal: Claude Code asks you questions"
[ -z "$project" ] || echo "One sign-in serves every project: \"$project\" is not needed any more."
# a session at work on this sign-in: its files must not change under it
[ -z "$(docker ps --quiet --filter volume="$volume")" ] || die "a live session runs on this sign-in: end it first"
image="$(docker image ls --filter label=talixio.code-image --format '{{.Tag}}' talixio-code | grep -E '^[0-9]+$' | sort -n | tail -n 1)"
[ -n "$image" ] || die "no session image here: ask the master once « run code-image », then run this again"
docker volume create --label talixio.code-login=shared "$volume" >/dev/null

# the same account, folder, settings and options as a live session: a question answered here is not asked there. Claude Code
# keeps everything in the sign-in's folder here; a session only takes the sign-in and your plain answers from it
as_session=(--rm --cap-drop=ALL --security-opt=no-new-privileges --pids-limit=1024 --memory=4g --tmpfs=/tmp --pull=never
    --user 65532:65532 --mount "type=volume,src=$volume,dst=$at" --env HOME=/home/agent --env "CLAUDE_CONFIG_DIR=$at/claude")
docker run "${as_session[@]}" --entrypoint mkdir "talixio-code:$image" -p -m 700 "$at/claude"
docker run -it "${as_session[@]}" --workdir /work/repo --entrypoint claude "talixio-code:$image" \
    --remote-control "Fleet: sign-in" --settings /usr/local/lib/talixio/live-settings.json --permission-mode bypassPermissions || true

if docker run "${as_session[@]}" --entrypoint claude "talixio-code:$image" auth status 2>/dev/null | grep -q '"authMethod": *"claude.ai"'; then
    # a session could have left another account's sign-in: sessions only run on the one noted here, out of their reach
    whose="$(docker run "${as_session[@]}" --entrypoint sh "talixio-code:$image" /usr/local/lib/talixio/account.sh "$at/claude" who)" \
        && [[ "$whose" =~ ^([0-9a-f-]{36})\ (.+)$ ]] || die "Claude's server did not say whose sign-in this is: run this again"
    read -r -p "This sign-in is the account ${BASH_REMATCH[2]}. Is it yours? [y/N] " yes
    if [[ ! "$yes" =~ ^[yYoO] ]]; then drop "$volume"; drop "$account"; die "that sign-in was removed: run this again and sign in with your account"; fi
    [[ "$whose" =~ ^([0-9a-f-]{36})\  ]]; drop "$account" >/dev/null
    docker volume create --label "talixio.code-account=${BASH_REMATCH[1]}" "$account" >/dev/null
    echo "ok: Claude Code is signed in for every project. In the master's fleet.env, give a project, or a whole account (name=https://github.com/you/*), the rule companion or live, then run fleet-secrets.sh."
else
    die "Claude Code is not signed in with a Claude subscription: run this again"
fi
