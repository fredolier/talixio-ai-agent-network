#!/usr/bin/env bash
# Rehearses the weekend's installation on a disposable machine (the CI runner: Ubuntu, systemd, Docker), with the
# scripts Fred will run, in his order, and then a development objective end to end:
#   fleet-master.sh --from-source → fleet-sessions-host.sh (same machine, over ssh) → fleet.env → fleet-secrets.sh
#   → « build the code sessions' image » given to the master → fleet-check.sh → a development objective given to the
#   master, which spawns code/lead, which starts a real session in a real container, which pushes its branch to a
#   forge and opens a draft merge request.
# Stand-ins, and only these: the model (fakes.py plays the master and the lead by the tools they are offered), the
# forge (https with its own CA, git over smart HTTP, GitLab's merge-request API), and Claude Code inside the session
# image (a script that commits HELLO.md: no Claude token in CI). The image is the one code-image builds, with that
# script and the forge's CA layered on top. Run as root. Test code: never part of an installation.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
ROOT="$(cd "$HERE/../../.." && pwd)"
DIR=/tmp/rehearsal
WORK=/var/lib/talixio/work
MODEL_PORT=8090
FORGE_PORT=8443
STATE=/var/lib/talixio/.talixio
step() { printf '\n######## %s\n' "$*"; }
die() { printf '\nREHEARSAL FAILED: %s\n' "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "run as root"
rm -rf "$DIR"; mkdir -p "$DIR/git"
: > "$DIR/events.jsonl"
diagnose() {
    [ $? -eq 0 ] && return
    printf '
######## Diagnostics
'
    journalctl -u talixio-agent -n 80 --no-pager 2>/dev/null | cut -c1-400 || true
    echo "--- stand-ins (last events)"; tail -n 40 "$DIR/events.jsonl" | cut -c1-600 || true
    command -v docker >/dev/null || return 0
    echo "--- containers"; docker ps -a --filter label=talixio.code || true
    for c in $(docker ps -aq --filter label=talixio.code); do docker logs --tail 40 "$c" 2>&1 | cut -c1-300; done
}
trap diagnose EXIT
trap 'printf "\nREHEARSAL FAILED at line %s: %s\n" "$LINENO" "$BASH_COMMAND" >&2' ERR

step "The forge: its CA, its certificate for the address sessions reach it at, a project"
# where session containers reach the host: docker0, or Docker's default when fleet-sessions-host.sh installs it later
bridge="$(ip -4 -o addr show docker0 2>/dev/null | awk '{ print $4 }' | cut -d/ -f1 || true)"
bridge="${bridge:-172.17.0.1}"
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=rehearsal CA" -keyout "$DIR/ca.key" -out "$DIR/ca.crt" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=forge" -keyout "$DIR/forge.key" -out "$DIR/forge.csr" 2>/dev/null
printf 'subjectAltName=IP:%s,IP:127.0.0.1\nbasicConstraints=CA:FALSE\n' "$bridge" > "$DIR/san.ext"
openssl x509 -req -in "$DIR/forge.csr" -CA "$DIR/ca.crt" -CAkey "$DIR/ca.key" -CAcreateserial -days 2 -extfile "$DIR/san.ext" -out "$DIR/forge.crt" 2>/dev/null
git init -q --bare -b main "$DIR/git/acme/e2e"
git -C "$DIR/git/acme/e2e" config http.receivepack true
seed="$(mktemp -d)"
git -C "$seed" init -q -b main
echo "# e2e" > "$seed/README.md"
git -C "$seed" add . && git -C "$seed" -c user.name=r -c user.email=r@r.invalid commit -qm init
git -C "$seed" push -q "$DIR/git/acme/e2e" main
python3 -u "$HERE/fakes.py" "$DIR" "$MODEL_PORT" "$FORGE_PORT" "$WORK" > "$DIR/fakes.log" 2>&1 &
for _ in $(seq 50); do grep -q fakes.ready "$DIR/events.jsonl" && break; sleep 0.2; done
grep -q fakes.ready "$DIR/events.jsonl" || die "the stand-ins did not start: $(cat "$DIR/fakes.log")"
echo "forge at https://$bridge:$FORGE_PORT/acme/e2e, model at http://127.0.0.1:$MODEL_PORT/v1"

# GitHub's runner image leaves /opt changeable by its own account (a fresh Debian does not): the master's service refuses
# to install below such a folder, and fleet-master.sh now says so up front. Put the runner's /opt back as Debian has it.
if [ -n "${GITHUB_ACTIONS:-}" ]; then chown root:root /opt && chmod 755 /opt; fi
step "1. fleet-master.sh --from-source (branch ${FLEET_BRANCH:-default})"
bash "$ROOT/scripts/setup/fleet-master.sh" --from-source

step "The master's model: the stand-in (Fred connects his provider in the web interface instead)"
cfg="$(systemctl cat talixio-agent | sed -n 's/.*--config[= ]"\{0,1\}\([^" ]*\).*/\1/p' | head -n1)"
[ -f "$cfg" ] || die "no configuration found for the service"
echo "configuration: $cfg"
install -d -o talixio-agent -g talixio-agent -m 755 "$WORK"
python3 - "$cfg" "$MODEL_PORT" "$WORK" <<'PY'
import sys
path, port, work = sys.argv[1:4]
text = open(path).read()
head, sep, rest = text.partition('state_dir = ".talixio"\n')
assert sep, "state_dir line not found"
text = head + sep + 'model = "standin"\n' + rest + f'''
[models.standin]
provider = "openai"
base_url = "http://127.0.0.1:{port}/v1"
model = "stand-in"

'''
# the folder where code/lead writes its briefs: fleet-master.sh grants it (0.56.6), the rehearsal no longer adds it
assert f'fs_write = ["{work}"]' in text, "fleet-master.sh did not grant the master its work folder"
open(path, "w").write(text)
PY
# checked as the service runs it: as root, packs owned by root would read as the master's own
runuser -u talixio-agent -- /opt/talixio/talixio-agent check --config "$cfg"
systemctl restart talixio-agent
for _ in $(seq 30); do curl -fsk https://127.0.0.1:7700/api/health >/dev/null 2>&1 && break; sleep 2; done

step "2. fleet-sessions-host.sh on this same machine (the master reaches it over ssh)"
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server >/dev/null
systemctl start ssh 2>/dev/null || systemctl start sshd
bash "$ROOT/scripts/setup/fleet-sessions-host.sh" "$(cat /root/fleet-setup/fleet-code.pub)"

step "3. fleet.env and fleet-secrets.sh"
cat > /root/fleet-setup/fleet.env <<ENV
CODE_SSH_HOST=fleet@127.0.0.1
CODE_SSH_HOSTKEY=$(awk '{ print $1" "$2 }' /etc/ssh/ssh_host_ed25519_key.pub)
CODE_MAX_PARALLEL=1
CODE_MAX_MINUTES=10
CODE_GIT_TOKEN=e2e-git-token-0123456789
CODE_PROJECTS=e2e=https://$bridge:$FORGE_PORT/acme/e2e|gitlab|pr=draft
CODE_CLAUDE_TOKEN=sk-ant-oat01-rehearsal-not-a-real-token
CODE_OPEN_PR=draft
ENV
bash "$ROOT/scripts/setup/fleet-secrets.sh"

token="$(cat "$STATE/api-token")"
api() { curl -fsSk -H "Authorization: Bearer $token" -H 'Content-Type: application/json' "$@"; }
mission() {   # mission <objective> <criterion> <minutes>: gives it to the master and waits for its end
    local id state
    id="$(api -X POST https://127.0.0.1:7700/api/missions -d "$(python3 -c 'import json,sys; print(json.dumps({"objective": sys.argv[1], "criterion": sys.argv[2]}))' "$1" "$2")" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')"
    echo "mission $id" >&2
    for _ in $(seq $(( $3 * 6 ))); do
        state="$(api "https://127.0.0.1:7700/api/missions/$id" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("state", "?"))')"
        [ "$state" = running ] || break
        sleep 10
    done
    api "https://127.0.0.1:7700/api/missions/$id" > "$DIR/mission-$id.json"
    python3 -c 'import json,sys; m = json.load(open(sys.argv[1])); print(m.get("state"), "|", (m.get("result") or "")[:1500])' "$DIR/mission-$id.json" >&2
    python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("state"))' "$DIR/mission-$id.json"
}

step "4. « Build the code sessions' image », asked of the master"
[ "$(mission "Build the code sessions' image: run code-image once." "code-image answered that the image is built." 30)" = achieved ] || die "the master did not build the image"
image="$(docker images talixio-code --format '{{.Repository}}:{{.Tag}}' | head -n1)"
[ -n "$image" ] || die "no talixio-code image after code-image"
echo "built: $image"

step "The session image, with the stand-in Claude Code and the forge's CA on top (no Claude token in CI)"
ctx="$(mktemp -d)"
cp "$DIR/ca.crt" "$ctx/rehearsal-ca.crt"
cat > "$ctx/claude" <<'SH'
#!/bin/bash
# stand-in for Claude Code in the rehearsal: reads the brief, commits HELLO.md, answers as `claude -p --output-format json`
cat > /dev/null
echo "hello from the rehearsal" > HELLO.md
git add HELLO.md && git -c user.name="Stand-in" -c user.email=stand-in@rehearsal.invalid commit -qm "Add HELLO.md"
printf '{"type":"result","is_error":false,"num_turns":1,"duration_ms":1200,"total_cost_usd":0,"result":"Added HELLO.md at the root."}\n'
SH
cat > "$ctx/Dockerfile" <<DOCKER
FROM $image
COPY rehearsal-ca.crt /usr/local/share/ca-certificates/rehearsal-ca.crt
COPY claude /usr/local/bin/claude
RUN chmod 755 /usr/local/bin/claude && update-ca-certificates >/dev/null
ENV NODE_EXTRA_CA_CERTS=/usr/local/share/ca-certificates/rehearsal-ca.crt
DOCKER
docker build -q -t "$image" "$ctx" >/dev/null

step "5. fleet-check.sh"
bash "$ROOT/scripts/setup/fleet-check.sh" || die "fleet-check.sh found something to fix"

step "6. A development objective, end to end"
state="$(mission "Development objective on project e2e: add HELLO.md at the root, in one Claude Code session, and open its draft merge request." "A branch with HELLO.md is pushed and its draft merge request is open." 20)"

step "Checks"
fail=0
check() { if eval "$2"; then echo "ok   $1"; else echo "FAIL $1"; fail=1; fi; }
branch="$(git -C "$DIR/git/acme/e2e" for-each-ref --format='%(refname:short)' 'refs/heads/fleet/*' | head -n1)"
check "the master's mission is achieved" '[ "$state" = achieved ]'
check "a branch fleet/hello-… was pushed to the forge ($branch)" '[ -n "$branch" ]'
check "it holds HELLO.md, on top of main" '[ -n "$branch" ] && git -C "$DIR/git/acme/e2e" show "$branch:HELLO.md" | grep -q "hello from the rehearsal" && git -C "$DIR/git/acme/e2e" merge-base --is-ancestor main "$branch"'
check "main did not move" '[ "$(git -C "$DIR/git/acme/e2e" rev-list --count main)" = 1 ]'
check "a draft merge request was opened for that branch, towards main" 'grep "forge.merge_request" "$DIR/events.jsonl" | python3 -c "import json,sys; r=[json.loads(l)[\"request\"] for l in sys.stdin]; b=sys.argv[1]; sys.exit(0 if any(x[\"source_branch\"]==b and x[\"target_branch\"]==\"main\" and x[\"title\"].startswith(\"Draft: \") for x in r) else 1)" "$branch"'
check "the git token went to the forge only with authentication asked (no token in a URL)" '! grep -q "e2e-git-token" <(docker ps -a --format "{{.Command}}")'
check "the session's container is gone after code-result" '[ -z "$(docker ps -aq --filter label=talixio.code)" ]'
sshq() { ssh -i /root/fleet-setup/fleet-code -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 fleet@127.0.0.1 "$@" 2>/dev/null; }
check "the master's key logs in on the sessions machine" 'sshq true'
bash "$ROOT/scripts/setup/fleet-sessions-host.sh" --revoke
check "after fleet-sessions-host.sh --revoke, it no longer does (PRD S-15)" '! sshq true'
[ "$fail" = 0 ] || die "see above"
echo; echo "REHEARSAL PASSED"
