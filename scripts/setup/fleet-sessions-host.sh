#!/usr/bin/env bash
# Prepares the machine that runs the agent team's Claude Code sessions (Debian or Ubuntu, a VM with
# nothing else of value on it): Docker, an account `fleet` that may use it, the master's ssh key,
# and ssh that accepts keys only. Run as root, with the public key fleet-master.sh printed:
#
#   sudo bash fleet-sessions-host.sh 'ssh-ed25519 AAAA… fleet-master@nas'
#   sudo bash fleet-sessions-host.sh 'ssh-ed25519 AAAA…' --from 203.0.113.7   # ssh only from that address
#
#   sudo bash fleet-sessions-host.sh --revoke                     # the master's access withdrawn, sessions stopped
#
# Running it again is safe. At the end it prints the two settings for the master's fleet.env
# (CODE_SSH_HOST, CODE_SSH_HOSTKEY) and how many sessions this machine can hold at once.
set -euo pipefail

ACCOUNT=fleet
# PRD S-15: the key is revocable at any time from this machine: the master can do nothing here without it
if [ "${1:-}" = --revoke ]; then
    [ "$(id -u)" = 0 ] || { echo "STOP: run as root" >&2; exit 1; }
    home="$(getent passwd "$ACCOUNT" | cut -d: -f6)" || { echo "no account $ACCOUNT here: nothing to revoke"; exit 0; }
    [ -f "$home/.ssh/authorized_keys" ] && : > "$home/.ssh/authorized_keys"
    pkill -u "$ACCOUNT" 2>/dev/null || true   # its open connections, if any
    if command -v docker >/dev/null; then
        ids="$(docker ps -q --filter label=talixio.code)"
        # shellcheck disable=SC2086
        [ -z "$ids" ] || docker stop -t 10 $ids >/dev/null
    fi
    echo "ok: the master's key no longer logs in as $ACCOUNT, and no code session runs here."
    if command -v docker >/dev/null && [ -n "$(docker volume ls -q --filter label=talixio.code-login)" ]; then
        echo "Your own Claude sign-ins for live sessions are still here: fleet-live-login.sh --forget <project> removes each one."
    fi
    echo "To let it back in: sudo bash $0 '<its public key>' (a new key from the master, if this one may have leaked)."
    exit 0
fi
key="${1:-}"
from=""
shift || true
while [ $# -gt 0 ]; do
    case "$1" in
        --from) from="${2:-}"; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

say() { printf '\n== %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }

say "Checks"
[ "$(id -u)" = 0 ] || die "run as root"
command -v apt-get >/dev/null || die "this script uses apt-get (Debian or Ubuntu)"
[[ "$key" =~ ^ssh-ed25519\ [A-Za-z0-9+/=]{60,}(\ [A-Za-z0-9@._-]+)?$ ]] || die "give the master's public key, the line fleet-master.sh printed (ssh-ed25519 AAAA…)"
if [ -n "$from" ]; then
    [[ "$from" =~ ^[0-9a-fA-F.:/]{3,45}$ ]] || die "--from takes an IP address or a network (203.0.113.7, 203.0.113.0/24)"
fi
# an ssh server that admits only some users (talixio-debian's security.ssh.allow_users) must admit this account
if command -v sshd >/dev/null || [ -x /usr/sbin/sshd ]; then
    allowed="$("$(command -v sshd || echo /usr/sbin/sshd)" -T -C "user=$ACCOUNT,host=fleet-master,addr=192.0.2.1" 2>/dev/null \
        | awk '$1 == "allowusers" { for (i = 2; i <= NF; i++) printf " %s", $i }')" || allowed=""
    if [ -n "$allowed" ] && ! printf '%s\n' $allowed | grep -qxE "$ACCOUNT(@.*)?"; then
        die "this ssh server only admits:$allowed. Add $ACCOUNT to that list where it is kept (talixio-debian: security.ssh.allow_users of this machine's declaration, then apply), then run this again."
    fi
fi
mem_gb=$(awk '/MemTotal/ { print int($2 / 1048576 + 0.5) }' /proc/meminfo)
cpus=$(nproc)
echo "ok: ${mem_gb} GB, ${cpus} CPUs"

say "Docker"
# the daemon, not only the client: the master installs docker-cli alone (fleet-master.sh), on the same machine too
if ! command -v dockerd >/dev/null; then
    DEBIAN_FRONTEND=noninteractive apt-get update -qq
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq docker.io >/dev/null
fi
systemctl enable --now docker >/dev/null 2>&1 || true
docker info >/dev/null 2>&1 || die "Docker does not answer: systemctl status docker"
echo "ok: $(docker --version)"

say "Account $ACCOUNT"
id "$ACCOUNT" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$ACCOUNT"
usermod -aG docker "$ACCOUNT"
home="$(getent passwd "$ACCOUNT" | cut -d: -f6)"
install -d -m 700 -o "$ACCOUNT" -g "$ACCOUNT" "$home/.ssh"
line="no-agent-forwarding,no-X11-forwarding,no-port-forwarding${from:+,from=\"$from\"} $key"
touch "$home/.ssh/authorized_keys"
grep -qxF "$line" "$home/.ssh/authorized_keys" || echo "$line" >> "$home/.ssh/authorized_keys"
chown "$ACCOUNT:$ACCOUNT" "$home/.ssh/authorized_keys"; chmod 600 "$home/.ssh/authorized_keys"
echo "ok: the master's key may log in as $ACCOUNT${from:+, from $from only}"

say "ssh: keys only"
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq openssh-server >/dev/null
install -d /etc/ssh/sshd_config.d
cat > /etc/ssh/sshd_config.d/50-fleet.conf <<'CONF'
# fleet-sessions-host.sh: no password sign-in on this machine (root's own rule is left to the rest of the
# configuration: this file is read first, and must not loosen it)
PasswordAuthentication no
KbdInteractiveAuthentication no
CONF
sshd -t || die "the ssh configuration does not check: /etc/ssh/sshd_config.d/50-fleet.conf"
# Debian 13 listens through ssh.socket, which starts ssh.service on the first connection. A reload (SIGHUP) of that
# socket-started daemon fails, so it is restarted instead: try-restart only when it runs (otherwise the next login
# starts it with the new file); KillMode=process keeps the open sessions, this one included.
if systemctl is-active -q ssh.socket 2>/dev/null; then systemctl try-restart ssh.service
elif systemctl is-active -q ssh 2>/dev/null; then systemctl reload ssh
elif systemctl is-active -q sshd 2>/dev/null; then systemctl reload sshd
else die "no ssh service runs here (ssh, sshd or ssh.socket)"; fi
echo "ok"
[ -s /root/.ssh/authorized_keys ] || echo "NOTE: root has no ssh key here: keep your current session open until you have checked you can still log in."

say "A first container"
runuser -u "$ACCOUNT" -- docker run --rm --pull=missing debian:stable-slim true >/dev/null || die "the account $ACCOUNT cannot run a container"
echo "ok: $ACCOUNT runs containers"

sessions=$(( (mem_gb - 2) / 4 )); [ $(( cpus / 2 )) -lt "$sessions" ] && sessions=$(( cpus / 2 ))
[ "$sessions" -lt 1 ] && sessions=1
[ "$sessions" -gt 4 ] && sessions=4
port="$(sshd -T 2>/dev/null | awk '/^port / && !p { print $2; p = 1 }')"   # no early exit: sshd would die of SIGPIPE under pipefail
ip4="$(hostname -I | awk '{ print $1 }')"
hostkey="$(awk '{ print $1" "$2 }' /etc/ssh/ssh_host_ed25519_key.pub)"
cat <<DONE

==================================================================================
 This machine is ready for code sessions. In the master's /root/fleet-setup/fleet.env:

   CODE_SSH_HOST=$ACCOUNT@$ip4$( [ "${port:-22}" != 22 ] && echo ":$port" )
   CODE_SSH_HOSTKEY=$hostkey
   CODE_MAX_PARALLEL=$sessions        # 4 GB and 2 CPUs per session, 2 GB kept for the system

 Check the address: it must be the one the master reaches (a public address, or the VPN one).
==================================================================================
DONE
