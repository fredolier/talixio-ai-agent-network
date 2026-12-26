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
RELEASES_PORT=8480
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
    journalctl -u talixio-fleet -u talixio-agent -n 80 --no-pager 2>/dev/null | cut -c1-400 || true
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
# the extensions Python asks for since 3.13, for fleet-check.sh
openssl req -x509 -newkey rsa:2048 -nodes -days 2 -subj "/CN=rehearsal CA" -addext "keyUsage=critical,keyCertSign,cRLSign" -keyout "$DIR/ca.key" -out "$DIR/ca.crt" 2>/dev/null
openssl req -newkey rsa:2048 -nodes -subj "/CN=forge" -keyout "$DIR/forge.key" -out "$DIR/forge.csr" 2>/dev/null
printf 'subjectAltName=IP:%s,IP:127.0.0.1\nbasicConstraints=CA:FALSE\nauthorityKeyIdentifier=keyid\n' "$bridge" > "$DIR/san.ext"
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
cfg="$(systemctl cat talixio-fleet | sed -n 's/.*--config[= ]"\{0,1\}\([^" ]*\).*/\1/p' | head -n1)"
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
systemctl restart talixio-fleet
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
echo "built: $image, $(docker image inspect --format '{{.Size}}' "$image" | awk '{ printf "%.1f GB", $1 / 1e9 }')"
# code-try itself, on a page whose button works and whose script fails: what an agent of the cluster sees of it
bash "$HERE/page-try.sh" "$ROOT/packs/code/code-try" || die "an agent cannot open a page in the image"

step "4b. The Debian package over this master: an upgrade that fails, one that works, a way back"
# the next version, built from the same tree: a new image version and a changed command (its secret is to confirm)
src=/root/fleet-setup/src
now="$(/opt/talixio/talixio-agent --version | awk '{ print $2 }')"
sed -i "0,/^version = \"$now\"/s//version = \"99.0.0\"/" "$src/Cargo.toml" "$src/releases.toml"
sed -i 's/^version = ".*"$/version = "99"/' "$src/packs/code/pack.toml"
echo "# rehearsal" >> "$src/packs/code/code-status"
(cd "$src" && /root/.cargo/bin/cargo build --release --offline -q)
case "$(uname -m)" in x86_64) arch=amd64 ;; *) arch=arm64 ;; esac
bash "$src/packaging/build-deb.sh" "$src/target/release/talixio-agent" "$arch" "$DIR/deb"
# the version published just before it, whose installation stops once it is running
broken="$(mktemp -d)"; chmod 755 "$broken"
cp -a "$src/packaging" "$src/scripts" "$src/Cargo.toml" "$src/LICENSE" "$broken/"
sed -i '0,/^version = "99.0.0"/s//version = "98.0.0"/' "$broken/Cargo.toml"
sed -i 's/^\[ -z "${FLEET_BIN:-}" \] || exit 0$/echo "broken on purpose"; exit 1/' "$broken/scripts/setup/fleet-master.sh"
grep -q "broken on purpose" "$broken/scripts/setup/fleet-master.sh" || die "the broken package is not broken"
bash "$broken/packaging/build-deb.sh" "$src/target/release/talixio-agent" "$arch" "$DIR/deb-broken"
chmod -R a+rX "$DIR/deb" "$DIR/deb-broken"
installed() { /opt/talixio/talixio-agent --version | awk '{ print $2 }'; }
stale() { curl -fsSk -H "Authorization: Bearer $(cat "$STATE/api-token")" https://127.0.0.1:7700/api/secrets | python3 -c 'import json,sys; print(sum(s["stale"] for s in json.load(sys.stdin)["secrets"]))'; }
on_version() {   # on_version <version> <when>
    [ "$(installed)" = "$1" ] && [ "$(stale)" = 0 ] || die "$2: version $(installed) instead of $1, $(stale) secret(s) to confirm"
    [ "$(sha256sum < /etc/talixio/talixio.toml)" = "$config" ] || die "$2: the configuration changed"
    echo "ok: $2: $1"
}
config="$(sha256sum < /etc/talixio/talixio.toml)"
one_service() {   # one_service <when>: ours under its name, the backup agent's own unit visible, as it was, and not started
    systemctl is-active -q talixio-fleet && systemctl is-enabled -q talixio-fleet || die "$1: talixio-fleet is not active, or does not start with the machine"
    [ ! -e /etc/systemd/system/talixio-agent.service ] || die "$1: the service of the former name is still there"
    [ "$(readlink -f "$(systemctl show -p FragmentPath --value talixio-agent)")" = "$backup" ] && [ "$(sha256sum < "$backup")" = "$backup_sum" ] \
        || die "$1: the backup agent's service changed: $(systemctl show -p FragmentPath -p LoadState talixio-agent | paste -sd' ')"   # /lib on Debian 12
    [ "$(systemctl show -p Environment --value talixio-fleet)" = REHEARSAL=kept ] && [ -z "$(systemctl show -p DropInPaths --value talixio-agent)" ] || die "$1: the person's settings did not follow the service"
    ! systemctl is-active -q talixio-agent || die "$1: the backup agent's service was started"
}
# both names at once, as an older package put over this one leaves them
both() { cp /etc/systemd/system/talixio-fleet.service /etc/systemd/system/talixio-agent.service; systemctl daemon-reload; systemctl enable talixio-agent; }
# as a master installed before 0.72.0: its service has the name of Talixio Backup's agent, whose own unit it hides
backup=/usr/lib/systemd/system/talixio-agent.service
printf '[Service]\nExecStart=/bin/sleep infinity\n[Install]\nWantedBy=multi-user.target\n' > "$backup"
backup_sum="$(sha256sum < "$backup")"
systemctl disable --now talixio-fleet
mv /etc/systemd/system/talixio-fleet.service /etc/systemd/system/talixio-agent.service
mkdir /etc/systemd/system/talixio-agent.service.d   # a setting of the person's, as `systemctl edit` writes it
printf '[Service]\nEnvironment=REHEARSAL=kept\n' > /etc/systemd/system/talixio-agent.service.d/override.conf
systemctl daemon-reload && systemctl enable --now talixio-agent
for _ in $(seq 30); do curl -fsk https://127.0.0.1:7700/api/health >/dev/null 2>&1 && break; sleep 2; done
export DEBIAN_FRONTEND=noninteractive
if apt-get install -y "$DIR/deb-broken/talixio-fleet_98.0.0_$arch.deb"; then die "apt did not see that the upgrade failed"; fi
on_version "$now" "after an upgrade that failed"; one_service "after an upgrade that failed"
apt-get install -y "$DIR/deb/talixio-fleet_99.0.0_$arch.deb" || die "the package was not installed"
on_version 99.0.0 "after the package"; one_service "after the package"
[ "$(dpkg-query -W -f '${Status}' talixio-fleet)" = "install ok installed" ] || die "dpkg: $(dpkg-query -W -f '${Status}' talixio-fleet)"
docker image inspect talixio-code:99 >/dev/null || die "the new version's image was not built"
fleet-update --rollback || die "going back failed"
on_version "$now" "after going back"; one_service "after going back"
both
dpkg-reconfigure talixio-fleet || die "the package was not set up again"
on_version 99.0.0 "after dpkg-reconfigure"; one_service "after an update that found both names"

step "4c. The same without a terminal: off, then asked through the API, systemd doing the rest"
fleet-update --rollback || die "going back failed"
on_version "$now" "before the button"
[ "$(api https://127.0.0.1:7700/api/update | python3 -c 'import json,sys; print(json.load(sys.stdin)["mode"])')" = off ] || die "updates without a terminal are on before anyone asked"
systemctl is-enabled -q talixio-fleet-update.path talixio-fleet-update.timer && die "the units are enabled by the package"
# in place of GitHub, on this machine: the package built above is the latest release
python3 "$ROOT/scripts/ci/rehearsal/github.py" 99.0.0 "$DIR/deb" "$RELEASES_PORT" & releases=$!
printf 'FLEET_GITHUB_API=http://127.0.0.1:%s\n' "$RELEASES_PORT" > /root/fleet-setup/update.env
last() { api https://127.0.0.1:7700/api/update | python3 -c 'import json,sys; u = json.load(sys.stdin); print(u.get("available"), (u.get("last") or {}).get("state"))'; }
until_last() {   # until_last <available and state> <seconds>
    local _
    for _ in $(seq "$2"); do [ "$(last 2>/dev/null)" = "$1" ] && return 0; sleep 1; done
    journalctl -u talixio-fleet-update.service -n 40 --no-pager; cat /var/lib/talixio-fleet/update.json /root/fleet-setup/auto.log
    die "the update stayed on « $(last) » instead of « $1 »"
}
fleet-auto button
until_last "99.0.0 None" 60
on_version "$now" "after a look by the button's mode"
# « check now »: the look of just before is made to be an hour old
looked() { api https://127.0.0.1:7700/api/update | python3 -c 'import json,sys; print(json.load(sys.stdin)["checked_at"])'; }
sed -i 's/"checked_at": [0-9]*/"checked_at": 1000/' /var/lib/talixio-fleet/update.json
api -X POST https://127.0.0.1:7700/api/update/check >/dev/null || die "a look now was refused"
for _ in $(seq 60); do [ "$(looked)" -gt 1000 ] && break; sleep 1; done
[ "$(looked)" -gt 1000 ] || die "nobody looked: $(cat /var/lib/talixio-fleet/update.json)"
on_version "$now" "after a look asked for"
api -X POST https://127.0.0.1:7700/api/update >/dev/null || die "the request was refused"
until_last "None updated" 600
on_version 99.0.0 "after the button"
systemctl is-active -q talixio-fleet-update.path || die "the button is not watched any more"
# by itself, but not a version the person went back from
fleet-update --rollback || die "going back failed"
fleet-auto auto
sleep 5; while [ "$(systemctl is-active talixio-fleet-update.service)" = activating ]; do sleep 1; done
on_version "$now" "after going back, in automatic mode"
rm /root/fleet-setup/update-refused
systemctl start talixio-fleet-update.service || true
on_version "$now" "while the version is only announced"
planned() { api https://127.0.0.1:7700/api/update | python3 -c 'import json,sys; print(json.load(sys.stdin)["planned_at"] or 0)'; }
due=$(( $(planned) / 1000 ))
[ "$due" -ge $(($(date +%s) + 28000)) ] && [ "$(date -d "@$due" +%H:%M)" = 03:00 ] || die "not announced for the night after: $(cat /var/lib/talixio-fleet/update.json)"
api -X POST https://127.0.0.1:7700/api/update/hold >/dev/null || die "the version announced could not be stopped"
until_last "99.0.0 held" 60
# the wait is over: stopped, it stays so; not stopped, it is installed
echo 'FLEET_NOTICE_S=0' >> /root/fleet-setup/update.env
systemctl start talixio-fleet-update.service || true
on_version "$now" "after it was stopped from the API"
rm /root/fleet-setup/update-refused
systemctl start talixio-fleet-update.service || true
on_version 99.0.0 "after the automatic update"
fleet-auto off
kill "$releases"; rm /root/fleet-setup/update.env
! grep -rqF "$(cat /root/fleet-setup/assistant-token)" /var/log/apt /var/log/dpkg.log || die "a token is in apt's log"
image=talixio-code:99

step "The session image, with the stand-in Claude Code and the forge's CA on top (no Claude token in CI)"
ctx="$(mktemp -d)"
cp "$DIR/ca.crt" "$ctx/rehearsal-ca.crt"
cp "$HERE/claude" "$HERE/account.js" "$ctx/"
cat > "$ctx/Dockerfile" <<DOCKER
FROM $image
COPY rehearsal-ca.crt /usr/local/share/ca-certificates/rehearsal-ca.crt
COPY claude /usr/local/bin/claude
COPY account.js /usr/local/lib/talixio/account.js
RUN chmod 755 /usr/local/bin/claude && update-ca-certificates >/dev/null
ENV NODE_EXTRA_CA_CERTS=/usr/local/share/ca-certificates/rehearsal-ca.crt
DOCKER
docker build -q -t "$image" "$ctx" >/dev/null

step "5. fleet-check.sh"
# the stand-in forge has its own CA, which this machine does not know
SSL_CERT_FILE="$DIR/ca.crt" bash "$ROOT/scripts/setup/fleet-check.sh" || die "fleet-check.sh found something to fix"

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
check "sessions that stay open share one sign-in, keep their memory and are stopped" 'bash "$HERE/open-sessions.sh" "$src/packs/code" "$bridge:$FORGE_PORT" "$DIR/git/acme/e2e" e2e-git-token-0123456789 "$DIR/ca.crt"'
sshq() { ssh -i /root/fleet-setup/fleet-code -o BatchMode=yes -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o ConnectTimeout=5 fleet@127.0.0.1 "$@" 2>/dev/null; }
check "the master's key logs in on the sessions machine" 'sshq true'
bash "$ROOT/scripts/setup/fleet-sessions-host.sh" --revoke
check "after fleet-sessions-host.sh --revoke, it no longer does (PRD S-15)" '! sshq true'
step "The package removed: the service is gone, what is the person's stays"
systemctl enable --now talixio-agent   # the backup agent, at work from here on
apt-get purge -y talixio-fleet
check "nothing looks for updates any more" '[ ! -e /usr/lib/systemd/system/talixio-fleet-update.path ] && [ ! -e /var/lib/talixio-fleet ] && ! systemctl is-active -q talixio-fleet-update.timer'
check "the service is gone" '! systemctl is-active -q talixio-fleet && [ ! -e /etc/systemd/system/talixio-fleet.service ]'
check "the backup agent's still runs" 'systemctl is-active -q talixio-agent && [ "$(sha256sum < "$backup")" = "$backup_sum" ]'
check "the configuration, the memory and the settings are kept" '[ -f /etc/talixio/talixio.toml ] && [ -f "$STATE/api-token" ] && [ -f /root/fleet-setup/fleet.env ]'
step "And installed on a machine without a master"
rm -rf /var/lib/talixio /etc/talixio /root/fleet-setup/assistant-token
apt-get install -y "$DIR/deb/talixio-fleet_99.0.0_$arch.deb"
check "a new master answers" 'curl -fsk https://127.0.0.1:7700/api/health >/dev/null && [ -s /root/fleet-setup/assistant-token ]'
check "beside the backup agent" 'systemctl is-active -q talixio-agent && [ "$(sha256sum < "$backup")" = "$backup_sum" ]'
step "Both names at once: a removal leaves none"
both
apt-get purge -y talixio-fleet
check "no master after the removal" '[ ! -e /etc/systemd/system/talixio-agent.service ] && [ ! -e /etc/systemd/system/talixio-fleet.service ] && [ "$(sha256sum < "$backup")" = "$backup_sum" ]'
[ "$fail" = 0 ] || die "see above"
echo; echo "REHEARSAL PASSED"
