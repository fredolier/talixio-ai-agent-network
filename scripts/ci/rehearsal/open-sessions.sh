#!/usr/bin/env bash
# Sessions that stay open, in real containers and volumes, with the pack's own commands: a sign-in made for one project by an
# earlier version serves two sessions of that project at once, on a repository the operator only opened by its account;
# each has its branch and its memory, is stopped by code-stop with its work pushed, and takes up its conversation.
# Usage: open-sessions.sh <packs/code> <forge host:port> <the forge's bare repository> <git token> <the forge's CA>
# Needs Docker, the sessions' image with the stand-in Claude Code, and the forge of fakes.py. Test code.
set -euo pipefail
pack="$(readlink -f "$1")"; forge="$2"; bare="$3"; token="$4"; ca="$5"
dir="$(mktemp -d)"; trap 'rm -rf "$dir"' EXIT
image="talixio-code:$(sed -n 's/^version = "\(.*\)"$/\1/p' "$pack/pack.toml" | head -n 1)"
fleet() {
    local command="$1"; shift
    env -i PATH="$PATH" TMPDIR="$dir" SSL_CERT_FILE="$ca" TALIXIO_AGENT=/opt/talixio/talixio-agent CODE_SSH_KEY=this-machine \
        CODE_PROJECTS="lab=https://$forge/acme/*|gitlab|companion|pr=off" CODE_GIT_TOKEN="$token" "$pack/$command" "$@" 2>&1
}
want() { grep -qF -- "$1" <<< "$2" || { printf 'open-sessions: "%s" is missing in:\n%s\n' "$1" "$2" >&2; docker ps -a >&2; exit 1; }; echo "ok   $1"; }
id_of() { grep -oE 'session cs-[0-9a-f]{12}' <<< "$1" | head -n 1 | cut -d' ' -f2; }
answered() {   # answered <id> [<words>]: until its first answer was pushed, or its journal says those words
    for _ in $(seq 60); do docker logs "talixio-code-$1" 2>&1 | grep -q "${2:-pushed to}" && return 0; sleep 1; done
    docker logs "talixio-code-$1" >&2; exit 1
}
inside() { docker run --rm --user 65532:65532 --mount "type=volume,src=$1,dst=/v" --entrypoint sh "$image" -c "$2"; }

# what fleet-live-login.sh left for one project before 0.71.0
docker volume create --label talixio.code-login=e2e talixio-code-login-e2e >/dev/null
docker run --rm --mount type=volume,src=talixio-code-login-e2e,dst=/home/agent/.claude --user 65532:65532 --entrypoint sh "$image" -c '
    cd /home/agent/.claude; echo "{\"claudeAiOauth\":{\"accessToken\":\"1290270d-985b-401b-8511-7a96c5755dc3\"}}" > .credentials.json; echo "{\"hasCompletedOnboarding\":true}" > .claude.json'
echo "Say hello." > "$dir/brief.md"

want "e2e	https://$forge/acme/e2e" "$(fleet code-repos)"
one="$(fleet code-start e2e one "$dir/brief.md" live)"; want "now serves every project" "$one"; want "branch fleet/one, open until" "$one"
two="$(fleet code-start e2e two "$dir/brief.md" live)"; want "branch fleet/two, open until" "$two"
one="$(id_of "$one")"; two="$(id_of "$two")"
answered "$one"; answered "$two"
# code nobody trusts, run apart from an open session: it compiles and runs Rust, and reaches neither the sign-in nor the network
apart="$(docker exec --user 65532:65532 --env HOME=/home/agent --env RUSTUP_HOME=/usr/local/rustup "talixio-code-$one" bash -c '
    mkdir /tmp/suspect && cd /tmp/suspect && cargo init -q --lib --name suspect
    printf "%s\n" "id -u" "cargo test -q" "cat /home/agent/.signin/claude/.credentials.json && echo SIGN-IN-READ || echo sign-in closed" \
        "touch /tmp/planted && echo SHARED-WRITTEN || echo shared closed" \
        "echo x >> /usr/local/bin/rustup && echo TOOL-CHANGED || echo tools closed" "echo x >> /usr/local/rustup/settings.toml && echo TOOL-CHANGED || echo settings closed" "node -e \"require(\\\"net\\\").connect(3128, \\\"127.0.0.1\\\").on(\\\"error\\\", () => console.log(\\\"network closed\\\")).on(\\\"connect\\\", () => { console.log(\\\"NETWORK-REACHED\\\"); process.exit(); })\"" > /tmp/try.sh
    run-apart /tmp/suspect /tmp/try.sh' 2>&1)" || true
for line in 65531 '1 passed' 'sign-in closed' 'shared closed' 'tools closed' 'settings closed' 'network closed' 'ended with status 0'; do want "$line" "$apart"; done
want "session $one already runs" "$(fleet code-start e2e one "$dir/brief.md" live)"
list="$(fleet code-status list)"
want "https://claude.ai/code/session_fleetone" "$list"; want "https://claude.ai/code/session_fleettwo" "$list"
want "shared" "$(inside talixio-code-login '[ -f /v/claude/.credentials.json ] && echo shared')"
want "moved" "$(inside talixio-code-login-e2e '[ ! -e /v/.credentials.json ] && echo moved')"

# as the master does at night: asked whether it could start again, stopped because nobody uses it, started again
want "it could start again" "$(fleet code-start e2e one "$dir/brief.md" live --could-again)"
want "is in use again" "$(fleet code-stop "$one" --idle=7200 || true)"
sleep 8   # its answer was read, and it has been idle for a few seconds
want "stopped by the team; pushed to fleet/one" "$(fleet code-stop "$one" --idle=2)"
want "had already ended" "$(fleet code-stop "$one" --idle=2 || true)"
want "A conversation: new, 0 kept" "$(git -C "$bare" log --format=%s fleet/one)"
again="$(fleet code-start e2e one "$dir/brief.md" live --again)"; again="$(id_of "$again")"
answered "$again"
want "A conversation: taken up, 1 kept" "$(git -C "$bare" log --format=%s fleet/one)"
[ "$(git -C "$bare" rev-list --count main..fleet/two)" = 1 ] || { echo "open-sessions: the second session's branch holds the first one's work" >&2; exit 1; }
want "stopped by the team" "$(fleet code-stop "$again")"

# the forge refuses what a session did: it is not idle, and its container outlives the next one of its name
printf '#!/bin/sh\nexit 1\n' > "$bare/hooks/pre-receive"; chmod 755 "$bare/hooks/pre-receive"
kept="$(id_of "$(fleet code-start e2e one "$dir/brief.md" live)")"
answered "$kept" "push refused"; sleep 8
want "is in use again" "$(fleet code-stop "$kept" --idle=2 || true)"
want "push refused" "$(fleet code-stop "$kept")"
rm "$bare/hooks/pre-receive"
next="$(fleet code-start e2e one "$dir/brief.md" live)"; want "is kept on" "$next"
want "exited 3" "$(fleet code-status "$kept")"
want "the container is kept" "$(fleet code-result "$kept")"
[ -n "$(docker ps -aq --filter "name=talixio-code-$kept")" ] || { echo "open-sessions: the work the forge refused was thrown away" >&2; exit 1; }
want "stopped by the team" "$(fleet code-stop "$(id_of "$next")")"

# a misled session puts another account's sign-in in the volume: the one that runs ends, no other starts on it
inside talixio-code-login 'echo "{\"claudeAiOauth\":{\"accessToken\":\"ffffffff-985b-401b-8511-7a96c5755dc3\"}}" > /v/claude/.credentials.json'
for _ in $(seq 60); do [ -n "$(docker ps -q --filter "name=talixio-code-$two")" ] || break; sleep 1; done
want "is not the owner's any more" "$(docker logs "talixio-code-$two" 2>&1)"
three="$(id_of "$(fleet code-start e2e three "$dir/brief.md" live)")"; docker wait "talixio-code-$three" >/dev/null
want "is not the owner's any more" "$(docker logs "talixio-code-$three" 2>&1)"
docker ps -aq --filter label=talixio.code | xargs -r docker rm -f >/dev/null
docker volume ls -q | grep '^talixio-code-' | xargs -r docker volume rm >/dev/null
