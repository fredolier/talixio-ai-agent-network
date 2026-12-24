#!/usr/bin/env bash
# Lets the master reach the sessions machine through this host, when that machine has no address the master can
# reach (a container on a Proxmox host's private bridge). Run as root on the host to go through (the Proxmox host):
#
#   sudo bash fleet-jump-host.sh 'ssh-ed25519 AAAA… fleet-master@…' --to 10.10.20.10 [--from 203.0.113.7]
#   sudo bash fleet-jump-host.sh --revoke             # the master can no longer go through
#
# For the pack "park" (the team's own machines), the same with the pack's own key and an account of its own:
#
#   sudo bash fleet-jump-host.sh '<park key>' --account fleet-park --to 127.0.0.1:8081      # the talixio-debian admin machine
#   sudo bash fleet-jump-host.sh '<park key>' --account fleet-park --to 10.10.20.201 --to 10.10.20.202   # the Proxmox host
#   sudo bash fleet-jump-host.sh --revoke --account fleet-park
#
# It makes an account `fleet-jump` (or --account) that cannot log in (no shell, no password) and whose only power is
# to open connections to each --to (port 22, or --to address:port): the key line says
# restrict,port-forwarding,permitopen="<address>:<port>",permitlisten="localhost:1" (port-forwarding would also let
# the key open ports here with ssh -R: naming one it cannot bind closes that). It never changes the ssh server's
# configuration: if it only admits some users (AllowUsers, as talixio-debian's pve-host role does), it stops and says what to add.
# Running it again is safe. At the end it prints what goes after a comma in the master's CODE_SSH_HOST and
# CODE_SSH_HOSTKEY.
set -euo pipefail

ACCOUNT=fleet-jump
say() { printf '\n== %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }

account_name() { [[ "$1" =~ ^fleet-[a-z][a-z0-9-]{0,20}$ ]] || die "--account takes a name that starts with fleet- (fleet-park)"; ACCOUNT="$1"; }

if [ "${1:-}" = --revoke ]; then
    if [ "${2:-}" = --account ]; then account_name "${3:-}"; fi
    [ "$(id -u)" = 0 ] || die "run as root"
    home="$(getent passwd "$ACCOUNT" | cut -d: -f6)" || { echo "no account $ACCOUNT here: nothing to revoke"; exit 0; }
    [ -f "$home/.ssh/authorized_keys" ] && : > "$home/.ssh/authorized_keys"
    pkill -u "$ACCOUNT" 2>/dev/null || true   # the connections going through now
    echo "ok: the master can no longer go through this host."
    echo "To let it back: sudo bash $0 '<its public key>' --account $ACCOUNT --to <address> (a new key from the master, if this one may have leaked)."
    exit 0
fi
key="${1:-}"
to=() from=""
shift || true
while [ $# -gt 0 ]; do
    case "$1" in
        --to) to+=("${2:-}"); shift 2 ;;
        --account) account_name "${2:-}"; shift 2 ;;
        --from) from="${2:-}"; shift 2 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

say "Checks"
[ "$(id -u)" = 0 ] || die "run as root"
[[ "$key" =~ ^ssh-ed25519\ [A-Za-z0-9+/=]{60,}(\ [A-Za-z0-9@._-]+)?$ ]] || die "give the master's public key, the line fleet-master.sh printed (ssh-ed25519 AAAA…)"
[ ${#to[@]} -gt 0 ] || die "--to: the address to reach, as this host reaches it (10.10.20.10, or 10.10.20.10:2222)"
[ ${#to[@]} -le 64 ] || die "--to: at most 64 addresses"
permit="" reach=""
for t in "${to[@]}"; do
    [[ "$t" =~ ^([0-9]{1,3}(\.[0-9]{1,3}){3}|[A-Za-z0-9][A-Za-z0-9.-]{0,252})(:([0-9]{1,5}))?$ ]] \
        || die "--to: the address to reach, as this host reaches it (10.10.20.10, or 10.10.20.10:2222)"
    permit+=",permitopen=\"${BASH_REMATCH[1]}:${BASH_REMATCH[4]:-22}\""
    reach+=" ${BASH_REMATCH[1]}:${BASH_REMATCH[4]:-22}"
done
if [ -n "$from" ]; then
    [[ "$from" =~ ^[0-9a-fA-F.:/]{3,45}$ ]] || die "--from takes an IP address or a network (203.0.113.7, 203.0.113.0/24)"
fi
command -v sshd >/dev/null || [ -x /usr/sbin/sshd ] || die "no ssh server here"
SSHD="$(command -v sshd || echo /usr/sbin/sshd)"
# what the ssh server would apply to this account (the first match of each keyword wins, Match blocks included)
eff="$("$SSHD" -T -C "user=$ACCOUNT,host=fleet-master,addr=${from%%/*}" 2>/dev/null || "$SSHD" -T -C "user=$ACCOUNT,host=fleet-master,addr=192.0.2.1" 2>/dev/null)" \
    || die "the ssh server's configuration cannot be read (sshd -T)"
allowed="$(printf '%s\n' "$eff" | awk '$1 == "allowusers" { for (i = 2; i <= NF; i++) printf " %s", $i }')"
if [ -n "$allowed" ] && ! printf '%s\n' $allowed | grep -qxE "$ACCOUNT(@.*)?"; then
    die "this ssh server only admits:$allowed. Add $ACCOUNT to that list where it is kept (talixio-debian: security.ssh.allow_users of this host's declaration, then apply), then run this again."
fi
fwd="$(printf '%s\n' "$eff" | awk '$1 == "allowtcpforwarding" { print $2 }')"
case "$fwd" in yes|all|local) ;; *) die "this ssh server refuses forwarding (AllowTcpForwarding ${fwd:-?}): going through it needs 'local' at least" ;; esac
echo "ok"

say "Account $ACCOUNT"
nologin="$(command -v nologin || echo /usr/sbin/nologin)"
id "$ACCOUNT" >/dev/null 2>&1 || useradd --create-home --shell "$nologin" "$ACCOUNT"
usermod --shell "$nologin" "$ACCOUNT" 2>/dev/null || true
passwd -l "$ACCOUNT" >/dev/null 2>&1 || true
home="$(getent passwd "$ACCOUNT" | cut -d: -f6)"
install -d -m 700 -o "$ACCOUNT" -g "$ACCOUNT" "$home/.ssh"
line="restrict,port-forwarding$permit,permitlisten=\"localhost:1\"${from:+,from=\"$from\"} $key"
# one key and its destinations: the file holds this line alone
( umask 077; printf '%s\n' "$line" > "$home/.ssh/authorized_keys.new" )
chown "$ACCOUNT:$ACCOUNT" "$home/.ssh/authorized_keys.new"
mv -f "$home/.ssh/authorized_keys.new" "$home/.ssh/authorized_keys"
echo "ok: the master's key may open connections to$reach through this host, and nothing else${from:+, from $from only}"

port="$(printf '%s\n' "$eff" | awk '$1 == "port" && !p { print $2; p = 1 }')"
hostkey="$(awk '{ print $1" "$2 }' /etc/ssh/ssh_host_ed25519_key.pub)"
if [ "$ACCOUNT" != fleet-jump ]; then
    cat <<DONE

==================================================================================
 The master can go through this host. In its /root/fleet-setup/fleet.env (PARK_API on the admin machine, PARK_JUMP on
 the Proxmox host):

   $ACCOUNT@<this host's address, as the master reaches it>$( [ "${port:-22}" != 22 ] && echo ":$port" )
   and its host key: $hostkey
==================================================================================
DONE
    exit 0
fi
cat <<DONE

==================================================================================
 The master can go through this host. In its /root/fleet-setup/fleet.env, after a comma:

   CODE_SSH_HOST=<as before>,$ACCOUNT@<this host's address, as the master reaches it>$( [ "${port:-22}" != 22 ] && echo ":$port" )
   CODE_SSH_HOSTKEY=<as before>,$hostkey

 fleet-install.sh --sessions-jump writes both itself.
==================================================================================
DONE
