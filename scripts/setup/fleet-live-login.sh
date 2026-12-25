#!/usr/bin/env bash
# Signs Claude Code in, once per project, for the live sessions of the pack `code` (those you follow and talk to from
# the Claude app). Run it yourself, as root, in a terminal of the machine that runs the code sessions, after the
# session image was built (code-image):
#
#   sudo bash fleet-live-login.sh demo            # opens Claude Code as a session of the project "demo" will
#   sudo bash fleet-live-login.sh --forget demo   # removes that sign-in from this machine
#
# Claude Code asks its own questions: the colours, your sign-in (it prints an address to open in your browser), whether
# you trust the work folder, whether it may act without asking (the container is disposable and closed), and Remote
# Control. Your answers stay in a Docker volume of this machine, one per project; the master never sees them. Then find
# "Fleet: sign-in of demo" in the Claude app, tab Code: if you can write to it there, it works. Type /exit to end.
# A sign-in lasts a few weeks: run this again when a session says that it has ended.
set -euo pipefail
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }

forget=0
[ "${1:-}" != --forget ] || { forget=1; shift; }
project="${1:-}"
[ $# -eq 1 ] && [[ "$project" =~ ^[a-z0-9][a-z0-9_-]{0,39}$ ]] || die "usage: fleet-live-login.sh [--forget] <project, as named in CODE_PROJECTS>"
command -v docker >/dev/null && docker info >/dev/null 2>&1 || die "Docker does not answer: run this as root on the machine that runs the code sessions"
volume="talixio-code-login-$project"

# a session at work on this sign-in: neither its questions nor its files may change under it
[ -z "$(docker ps --quiet --filter label=talixio.code-live="$project")" ] || die "a live session of $project runs: end it first"

if [ "$forget" = 1 ]; then
    docker volume inspect "$volume" >/dev/null 2>&1 || { echo "no sign-in for $project here: nothing to remove"; exit 0; }
    # an ended session whose result nobody read yet still holds the volume
    old="$(docker ps --all --quiet --filter label=talixio.code-live="$project")"
    # shellcheck disable=SC2086
    [ -z "$old" ] || docker rm $old >/dev/null
    docker volume rm "$volume" >/dev/null
    echo "ok: the sign-in for $project is no longer on this machine."
    echo "To make it worthless anywhere it could have been copied, sign out Claude Code at https://claude.ai/settings/account too."
    exit 0
fi

[ -t 0 ] && [ -t 1 ] || die "run this in a terminal: Claude Code asks you questions"
image="$(docker image ls --filter label=talixio.code-image --format '{{.Tag}}' talixio-code | grep -E '^[0-9]+$' | sort -n | tail -n 1)"
[ -n "$image" ] || die "no session image here: ask the master once « run code-image », then run this again"
docker volume create --label talixio.code-login="$project" "$volume" >/dev/null

# the same account, folder, settings and options as a live session: a question answered here is not asked there
docker run --rm -it --cap-drop=ALL --security-opt=no-new-privileges --pids-limit=1024 --memory=4g --tmpfs=/tmp --pull=never \
    --user 65532:65532 --workdir /work/repo --mount "type=volume,src=$volume,dst=/home/agent/.claude" \
    --env HOME=/home/agent --env CLAUDE_CONFIG_DIR=/home/agent/.claude --entrypoint claude "talixio-code:$image" \
    --remote-control "Fleet: sign-in of $project" --settings /usr/local/lib/talixio/live-settings.json --permission-mode bypassPermissions || true

if docker run --rm --cap-drop=ALL --security-opt=no-new-privileges --pull=never --user 65532:65532 \
    --mount "type=volume,src=$volume,dst=/home/agent/.claude" --env HOME=/home/agent --env CLAUDE_CONFIG_DIR=/home/agent/.claude \
    --entrypoint claude "talixio-code:$image" auth status 2>/dev/null | grep -q '"authMethod": *"claude.ai"'; then
    echo "ok: Claude Code is signed in for $project. In the master's fleet.env, give the project the rule live (…|live) or companion (…|companion), then run fleet-secrets.sh."
else
    die "Claude Code is not signed in with a Claude subscription for $project: run this again"
fi
