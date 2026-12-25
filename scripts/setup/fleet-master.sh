#!/usr/bin/env bash
# Sets up the master of a Talixio Agent Network on a Debian or Ubuntu machine (a small VM is enough),
# as a service under its dedicated account, with the packs for code sessions, the assistant's
# library, publishing, watching and auditing. Run as root; running it again is safe.
#
# Since 0.58.0 this installs the Debian package talixio-fleet (fleet-update.sh), whose installation runs this script
# in its turn; later versions come with apt.
#
#   sudo bash fleet-master.sh                  # the release that matches this script, or newer
#   sudo bash fleet-master.sh --from-source    # build it here from the branch, instead of a release
#
# At the end it prints what to copy into the assistant (address, token, certificate fingerprint)
# and the ssh public key to give the machine that runs the code sessions (fleet-sessions-host.sh).
# Nothing secret leaves this machine: the token and the private key stay in /root/fleet-setup.
# A private repository: TALIXIO_GITHUB_TOKEN=github_pat_… (read only), see below.
set -euo pipefail

NEED="0.70.0"                       # the first version whose service is named talixio-fleet; an older master is updated
REPO="${TALIXIO_REPO:-fredolier/talixio-ai-agent-network}"   # owner/name
# A private repository: TALIXIO_GITHUB_TOKEN, a fine-grained token with Contents: Read on it alone (fleet-install.sh
# passes it on standard input). It goes to api.github.com and to git over https, from a file or the environment, never
# on a command line.
BRANCH="${FLEET_BRANCH:-main}"   # for --from-source
PACKS=(code assistant watch oversight publish infra prospect staffing debian park)
SETUP=/root/fleet-setup
EXE=/opt/talixio/talixio-agent
CONFIG=/etc/talixio/talixio.toml
STATE=/var/lib/talixio/.talixio
ACCOUNT=talixio-agent
SERVICE=talixio-fleet   # talixio-agent before 0.70.0: `service install` takes the former one over
PORT=7700

from_source=0
for a in "$@"; do
    case "$a" in
        --from-source) from_source=1 ;;
        -h|--help) sed -n '2,15p' "$0"; exit 0 ;;
        *) echo "unknown option: $a" >&2; exit 2 ;;
    esac
done

say() { printf '\n== %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
newer_or_same() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | sed -n 1p)" = "$2" ]; }   # $1 >= $2

say "Checks"
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] && [[ "$REPO" != *..* ]] || die "TALIXIO_REPO: owner/name"
[ "$(id -u)" = 0 ] || die "run as root (sudo bash $0)"
[ "$(uname -s)" = Linux ] || die "Linux only"
command -v systemctl >/dev/null || die "systemd is needed (the master runs as a service)"
command -v apt-get >/dev/null || die "this script uses apt-get (Debian or Ubuntu)"
mem_mb=$(awk '/MemTotal/ { print int($2 / 1024) }' /proc/meminfo)
[ "$mem_mb" -ge 900 ] || die "at least 1 GB of memory is needed (found ${mem_mb} MB)"
if ss -ltn 2>/dev/null | awk '{ print $4 }' | grep -q ":$PORT\$" && ! systemctl is-active -q "$SERVICE" 2>/dev/null \
    && ! grep -qs '" root --config "' /etc/systemd/system/talixio-agent.service; then
    die "port $PORT is already taken by another program"
fi
for d in / /opt; do   # the service refuses to install under a folder another account can change: say it now, not 15 minutes later
    [ -d "$d" ] || continue
    [ "$(stat -c %u "$d")" = 0 ] && [ $(( 0$(stat -c %a "$d") & 022 )) = 0 ] \
        || die "$d can be changed by an account other than root ($(stat -c '%U %a' "$d")); fix: chown root:root $d && chmod go-w $d"
done
echo "ok: Linux $(uname -m), ${mem_mb} MB, systemd, apt"

if [ -z "${FLEET_BIN:-}" ]; then   # the package depends on them, and apt cannot run inside apt
say "Tools the packs use (curl, ssh, python3, the docker client)"
DEBIAN_FRONTEND=noninteractive apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq curl ca-certificates openssh-client python3 >/dev/null
# The code pack drives the sessions machine's Docker over ssh (DOCKER_HOST=ssh://): the master needs the docker CLIENT
# only, never a daemon (and its account is never in a docker group). Debian 13 ships it alone (docker-cli); on Debian 12
# docker.io brings a daemon too, which is stopped and disabled here.
if ! command -v docker >/dev/null; then
    if ! DEBIAN_FRONTEND=noninteractive apt-get install -y -qq docker-cli >/dev/null 2>&1; then
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq docker.io >/dev/null || die "cannot install the docker client (docker-cli or docker.io)"
        systemctl disable --now docker.service docker.socket >/dev/null 2>&1 || true
    fi
fi
command -v docker >/dev/null || die "the docker client is not installed"
echo "ok: $(docker --version)"
fi
install -d -m 700 "$SETUP" "$SETUP/bin"

say "The talixio-agent executable (version $NEED or newer)"
have=""
[ -x "$EXE" ] && have="$("$EXE" --version | awk '{ print $2 }')"
if [ -n "${FLEET_BIN:-}" ]; then   # the package talixio-fleet: this executable, which it brought
    bin="$FLEET_BIN"
    got="$("$bin" --version | awk '{ print $2 }')"
    newer_or_same "$got" "$NEED" || die "$bin is version $got, $NEED is needed"
    echo "ok: $got (was: ${have:-none})"
elif [ -n "$have" ] && newer_or_same "$have" "$NEED"; then
    echo "ok: installed $have"
    bin="$EXE"
else
    auth=()
    if [ -n "${TALIXIO_GITHUB_TOKEN:-}" ]; then
        (umask 077 && printf 'Authorization: Bearer %s\n' "$TALIXIO_GITHUB_TOKEN" > "$SETUP/github-auth")
        auth=(-H @"$SETUP/github-auth")
        trap 'rm -f "$SETUP/github-auth"' EXIT   # the read token does not stay on the master's disk
    fi
    latest="$(curl -fsSL "${auth[@]}" "https://api.github.com/repos/$REPO/releases/latest" | python3 -c 'import json,sys; print(json.load(sys.stdin)["tag_name"].lstrip("v"))' 2>/dev/null || true)"
    if [ "$from_source" = 0 ] && [ -n "$latest" ] && newer_or_same "$latest" "$NEED"; then
        # the Debian package: it runs this script again with its own executable, keeps what is there, and apt updates it later
        updater="$(cd "$(dirname "$0")" && pwd)/fleet-update.sh"
        [ -f "$updater" ] || { updater="$SETUP/fleet-update.sh"; curl -fsSL "${auth[@]}" -H 'Accept: application/vnd.github.raw' "https://api.github.com/repos/$REPO/contents/scripts/setup/fleet-update.sh?ref=v$latest" -o "$updater"; }
        TALIXIO_REPO="$REPO" bash "$updater"
        bin="$EXE"
    elif [ "$from_source" = 1 ]; then
        echo "building from $BRANCH (latest release: ${latest:-none}), about 15 minutes"
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq build-essential git pkg-config >/dev/null
        [ -x /root/.cargo/bin/cargo ] || curl --proto '=https' --tlsv1.2 -fsSL https://sh.rustup.rs | sh -s -- -y --profile minimal >/dev/null
        rm -rf "$SETUP/src"
        if [ -n "${TALIXIO_GITHUB_TOKEN:-}" ]; then   # the token as git's header for github.com, from the environment
            GIT_CONFIG_COUNT=1 GIT_CONFIG_KEY_0="http.https://github.com/.extraheader" \
                GIT_CONFIG_VALUE_0="Authorization: Basic $(printf 'x-access-token:%s' "$TALIXIO_GITHUB_TOKEN" | base64 -w0)" \
                git clone -q --depth 1 --branch "$BRANCH" "https://github.com/$REPO.git" "$SETUP/src"
        else
            git clone -q --depth 1 --branch "$BRANCH" "https://github.com/$REPO.git" "$SETUP/src"
        fi
        (cd "$SETUP/src" && /root/.cargo/bin/cargo build --release --locked -q)
        install -m 755 "$SETUP/src/target/release/talixio-agent" "$SETUP/bin/talixio-agent"
        bin="$SETUP/bin/talixio-agent"
    else
        die "the latest published release is ${latest:-none}, older than $NEED. Publish one (Actions → publish → Run workflow), or run again with --from-source"
    fi
    got="$("$bin" --version | awk '{ print $2 }')"
    newer_or_same "$got" "$NEED" || die "got version $got, $NEED is needed"
    echo "ok: $got"
fi

say "Configuration"
if [ -f "$CONFIG" ]; then
    echo "kept: $CONFIG (already there)"
    cfg="$CONFIG"
else
    cfg="$SETUP/talixio.toml"
    cat > "$cfg" <<'TOML'
# The master of the person's agent team, set up by fleet-master.sh. Models and providers are
# connected from the master's web interface (Models), keys stay in its state directory.
name = "fleet"
role = "orchestrator"
instructions = """
You lead the person's agent team. Give each mission to one specialised child (a role from the installed list,
the fewest rights it needs), named after the mission, and follow it; never do the work yourself. Code goes through
a code/lead child and its sessions, or a code/worker child when the mission asks for one, never through you. Check a child's evidence before you close a mission.
Close every mission of the API with finish_api_mission: the outcome, what was done, its evidence, and what the
person must do next. When a right, a secret or a decision is missing, close it as impossible and say what would
unblock it: never work around it. Spending money, publishing outside a standing objective, deleting and merging
belong to the person.
"""
# reachable by the assistant on the local network; never open this port to the internet
listen = "0.0.0.0:7700"
state_dir = ".talixio"

[capabilities.spawn]
max_children = 6
max_depth = 2
TOML
    "$bin" check --config "$cfg" >/dev/null
    echo "written and checked: $cfg"
fi

say "Service"
if systemctl is-enabled -q "$SERVICE" 2>/dev/null && [ "$bin" = "$EXE" ]; then
    echo "ok: already installed"
else
    # systemd refuses a sixth start within ten seconds: starts made before this script do not count
    systemctl reset-failed "$SERVICE" 2>/dev/null || true
    "$bin" service install --config "$cfg"
    # an older master had the name of Talixio Backup's agent, and hid its service
    if systemctl cat talixio-agent.service >/dev/null 2>&1 && ! systemctl is-enabled -q talixio-agent.service 2>/dev/null; then
        echo "another program's service talixio-agent is on this machine and does not start with it: sudo systemctl enable --now talixio-agent"
    fi
fi
# the folder where the team writes its work (a code session's brief is a file there; a child gets it only if
# given). Made once the service has made the account and its home, then granted, in a configuration kept too
install -d -o "$ACCOUNT" -g "$ACCOUNT" -m 700 /var/lib/talixio/work
if grep -q '^fs_write' "$CONFIG"; then
    echo "ok: the master has its folders"
elif grep -q '^\[capabilities\]' "$CONFIG"; then
    echo "warning: $CONFIG has a [capabilities] table without fs_write: add fs_read and fs_write = [\"/var/lib/talixio/work\"] there"
else
    cat >> "$CONFIG" <<'TOML'

[capabilities]
fs_read = ["/var/lib/talixio/work"]
fs_write = ["/var/lib/talixio/work"]
TOML
    ( cd /tmp && runuser -u "$ACCOUNT" -- "$EXE" check --config "$CONFIG" >/dev/null ) || die "$CONFIG: the work folder was refused"
    echo "ok: the master's work folder /var/lib/talixio/work"
fi
for p in "${PACKS[@]}"; do
    "$EXE" pack install "$p" --replace >/dev/null
done
"$EXE" pack verify >/dev/null
echo "packs: ${PACKS[*]}"
systemctl reset-failed "$SERVICE" 2>/dev/null || true
systemctl restart "$SERVICE"
for _ in $(seq 1 30); do
    curl -fsk "https://127.0.0.1:$PORT/api/health" >/dev/null 2>&1 && break
    sleep 2
done
curl -fsk "https://127.0.0.1:$PORT/api/health" >/dev/null || die "the master does not answer on port $PORT: journalctl -u $SERVICE -n 50"
echo "ok: the master answers on port $PORT"

say "Key for the code sessions' machine"
[ -f "$SETUP/fleet-code" ] || ssh-keygen -q -t ed25519 -N '' -C "fleet-master@$(hostname)" -f "$SETUP/fleet-code"
echo "ok: $SETUP/fleet-code (private, stays here)"

say "Token for the assistant"
if [ ! -s "$SETUP/assistant-token" ]; then
    runuser -u "$ACCOUNT" -- "$EXE" token add assistant --scope approve --state-dir "$STATE" > "$SETUP/assistant-token.new"
    mv "$SETUP/assistant-token.new" "$SETUP/assistant-token"
    chmod 600 "$SETUP/assistant-token"
fi
echo "ok: $SETUP/assistant-token"

# the package's installation says the rest itself, without the token: apt keeps what it shows in a file
[ -z "${FLEET_BIN:-}" ] || exit 0

ip4="$(hostname -I 2>/dev/null | awk '{ print $1 }')"
fp="$(timeout -k 5 10 runuser -u "$ACCOUNT" -- cat "$STATE/tls-fingerprint" | tr -d ' \n')"
cat <<DONE

==================================================================================
 The master is up. Next:

 1. In the assistant: Settings → Connected accounts → My agent team
      Agent team address           https://${ip4:-<this machine>}:$PORT
      Agent team token             $(cat "$SETUP/assistant-token")
      Master certificate fingerprint  $fp

 2. On the code sessions' machine (as root), with this line:
      sudo bash fleet-sessions-host.sh '$(cat "$SETUP/fleet-code.pub")'

 3. Back here: fill $SETUP/fleet.env (model: fleet.env.example), then
      sudo bash fleet-secrets.sh && sudo bash fleet-check.sh

 The master's web interface: https://${ip4:-<this machine>}:$PORT  (its sign-in token:
 sudo cat $STATE/api-token). Connect a model provider there (Models) before giving missions.
==================================================================================
DONE
