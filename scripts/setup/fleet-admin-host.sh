#!/usr/bin/env bash
# Prepares the fleet's admin machine (an instance of talixio-debian, where talixio-cli knows the machines) for the
# master's pack "debian": an account `fleet` that the master reaches with its own key, a copy of what talixio-cli and
# ssh need to find the machines, a key of its own to reach them, and narrow sudo rules (never a shell). Run as root,
# with the public key fleet-install.sh or the master gave (/root/fleet-setup/debian-key.pub on the master):
#
#   sudo bash fleet-admin-host.sh 'ssh-ed25519 AAAA… fleet-debian@master'
#        [--from 192.0.2.10]          the master's key accepted from that address only
#        [--root /srv/talixio-debian] the talixio-debian checkout (found in the usual places otherwise)
#        [--like alice]               whose talixio-cli configuration and ssh settings to copy (default: who ran sudo)
#        [--key ~alice/.ssh/id_ed25519]  reuse that key to reach the machines (default: a new key, printed to deploy)
#        [--sudo '/usr/bin/apt-get,…'] what `fleet` may run as root, comma-separated (default: apt-get, systemctl
#                                      restart/status, talixio-cli)
#
#   sudo bash fleet-admin-host.sh --revoke     the master's key no longer logs in, its connections are cut
#
# Running it again is safe and refreshes the copies. It changes nothing in sshd's configuration (this machine is
# yours). At the end it prints the settings for the master's fleet.env (DEBIAN_SSH_HOST, DEBIAN_SSH_HOSTKEY, DEBIAN_ROOT).
set -euo pipefail

ACCOUNT=fleet
say() { printf '\n== %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
[ "$(id -u)" = 0 ] || die "run as root (sudo bash $0)"

if [ "${1:-}" = --revoke ]; then
    home="$(getent passwd "$ACCOUNT" | cut -d: -f6)" || { echo "no account $ACCOUNT here: nothing to revoke"; exit 0; }
    [ -f "$home/.ssh/authorized_keys" ] && : > "$home/.ssh/authorized_keys"
    pkill -u "$ACCOUNT" 2>/dev/null || true
    echo "ok: the master's key no longer logs in as $ACCOUNT, and its connections are closed."
    echo "To let it back in: sudo bash $0 '<its public key>'."
    exit 0
fi

key="${1:-}"; shift || true
from="" root="" like="${SUDO_USER:-}" reuse="" allowed=""
while [ $# -gt 0 ]; do
    case "$1" in
        --from) from="${2:-}"; shift 2 ;;
        --root) root="${2:-}"; shift 2 ;;
        --like) like="${2:-}"; shift 2 ;;
        --key) reuse="${2:-}"; shift 2 ;;
        --sudo) allowed="${2:-}"; shift 2 ;;
        *) die "unknown option: $1" ;;
    esac
done

say "Checks"
[[ "$key" =~ ^ssh-ed25519\ [A-Za-z0-9+/=]{60,}(\ [A-Za-z0-9@._-]+)?$ ]] || die "give the master's public key for this machine (ssh-ed25519 AAAA…)"
if [ -n "$from" ]; then
    [[ "$from" =~ ^[0-9a-fA-F.:/]{3,45}$ ]] || die "--from takes an IP address or a network (192.0.2.10, 192.0.2.0/24)"
fi
if [ -n "$like" ]; then
    [ "$like" != root ] || like=""
    [ -z "$like" ] || getent passwd "$like" >/dev/null || die "--like: no account $like here"
fi
[ -z "$reuse" ] || [ -f "$reuse" ] || die "--key: no file $reuse"
if [ -z "$root" ]; then
    for d in ${like:+"$(getent passwd "$like" | cut -d: -f6)/talixio-debian"} /srv/talixio-debian /opt/talixio-debian /root/talixio-debian; do
        [ -d "$d/.git" ] && { root="$d"; break; }
    done
fi
[ -z "$root" ] || [ -d "$root" ] || die "--root: no folder $root"
command -v sshd >/dev/null || [ -x /usr/sbin/sshd ] || die "no ssh server here: apt-get install openssh-server"
if [ -z "$allowed" ]; then
    # apt-get as a whole (updates, installs); systemctl only to restart or look, never edit, link or enable a unit
    list=()
    p="$(command -v apt-get || true)"; [ -z "$p" ] || list+=("$p")
    p="$(command -v systemctl || true)"; [ -z "$p" ] || list+=("$p restart *" "$p status *")
    p="$(command -v talixio-cli || true)"; [ -z "$p" ] || list+=("$p")
    allowed="$(IFS=,; echo "${list[*]}")"
fi
[ -n "$allowed" ] || die "no command found for the sudo rules (give --sudo)"
IFS=, read -r -a cmds <<< "$allowed"
for i in "${!cmds[@]}"; do
    c="$(echo "${cmds[$i]}" | sed 's/^ *//; s/ *$//')"; cmds[$i]="$c"
    [[ "$c" =~ ^/[A-Za-z0-9/._-]+(\ [A-Za-z0-9*._/=-]+)*$ ]] || die "--sudo: each entry is an absolute path, then plain words or * ($c)"
    exe="${c%% *}"
    case "$(basename "$exe")" in
        bash|sh|dash|zsh|su|sudo|env|python*|perl|vi|vim|nano|less|more|find|tee|cp|mv|dd|chmod|chown|visudo) die "--sudo: $exe would give a shell or any file" ;;
    esac
    [ -x "$exe" ] || die "--sudo: $exe is not an executable here"
done
echo "ok${like:+: copying the settings of $like}${root:+, checkout $root}"

say "Account $ACCOUNT"
id "$ACCOUNT" >/dev/null 2>&1 || useradd --create-home --shell /bin/bash "$ACCOUNT"
passwd -l "$ACCOUNT" >/dev/null 2>&1 || true   # by key only, never a password
home="$(getent passwd "$ACCOUNT" | cut -d: -f6)"
install -d -m 700 -o "$ACCOUNT" -g "$ACCOUNT" "$home/.ssh" "$home/.config"
line="no-agent-forwarding,no-X11-forwarding,no-port-forwarding${from:+,from=\"$from\"} $key"
touch "$home/.ssh/authorized_keys"
grep -qxF "$line" "$home/.ssh/authorized_keys" || echo "$line" >> "$home/.ssh/authorized_keys"
chown "$ACCOUNT:$ACCOUNT" "$home/.ssh/authorized_keys"; chmod 600 "$home/.ssh/authorized_keys"
echo "ok: the master's key may log in as $ACCOUNT${from:+, from $from only}"

say "What talixio-cli and ssh need to find the machines"
if [ -n "$like" ]; then
    src="$(getent passwd "$like" | cut -d: -f6)"
    if [ -d "$src/.config/talixio-cli" ]; then
        rm -rf "$home/.config/talixio-cli"
        cp -r "$src/.config/talixio-cli" "$home/.config/talixio-cli"
        echo "ok: $src/.config/talixio-cli copied"
    else
        echo "note: $like has no ~/.config/talixio-cli (the groups in /etc/talixio-cli are read where they are)"
    fi
    for f in known_hosts config; do
        [ -f "$src/.ssh/$f" ] && install -m 600 "$src/.ssh/$f" "$home/.ssh/$f" && echo "ok: ~/.ssh/$f copied"
    done
    if [ -f "$home/.ssh/config" ] && grep -qiE '^[[:space:]]*(IdentityFile|ProxyCommand|LocalCommand)' "$home/.ssh/config"; then
        echo "note: ~/.ssh/config names identity files or commands of $like: check them in $home/.ssh/config"
    fi
fi
chown -R "$ACCOUNT:$ACCOUNT" "$home/.config" "$home/.ssh"

say "The key $ACCOUNT reaches the machines with"
if [ -n "$reuse" ]; then
    install -m 600 -o "$ACCOUNT" -g "$ACCOUNT" "$reuse" "$home/.ssh/id_ed25519"
    [ -f "$reuse.pub" ] && install -m 644 -o "$ACCOUNT" -g "$ACCOUNT" "$reuse.pub" "$home/.ssh/id_ed25519.pub"
    echo "ok: $reuse copied (the machines already accept it)"
    new_key=""
elif [ -f "$home/.ssh/id_ed25519" ]; then
    echo "ok: kept the key already there"
    new_key="$(cat "$home/.ssh/id_ed25519.pub")"
else
    runuser -u "$ACCOUNT" -- ssh-keygen -q -t ed25519 -N '' -C "fleet@$(hostname)" -f "$home/.ssh/id_ed25519"
    new_key="$(cat "$home/.ssh/id_ed25519.pub")"
    echo "ok: a new key, to add on the machines (below)"
fi

say "sudo rules (commands only, never a shell)"
rules="$(mktemp)"
printf '# fleet-admin-host.sh: what the agent team may run as root on this admin machine, after your approval\nDefaults:%s !requiretty\n%s ALL=(root) NOPASSWD: %s\n' \
    "$ACCOUNT" "$ACCOUNT" "$(IFS=,; echo "${cmds[*]}" | sed 's/,/, /g')" > "$rules"
visudo -cqf "$rules" || { rm -f "$rules"; die "the sudo rules do not check"; }
install -m 440 -o root -g root "$rules" /etc/sudoers.d/fleet; rm -f "$rules"
echo "ok: $ACCOUNT may run as root: $(IFS=,; echo "${cmds[*]}" | sed 's/,/, /g')"
echo "note: each run still waits for your approval of the exact command; apt-get can run hooks as root, so read what you approve"

port="$(sshd -T 2>/dev/null | awk '/^port / && !p { print $2; p = 1 }')"   # no early exit: sshd would die of SIGPIPE under pipefail
ip4="$(hostname -I | awk '{ print $1 }')"
hostkey="$(awk '{ print $1" "$2 }' /etc/ssh/ssh_host_ed25519_key.pub)"
cat <<DONE

==================================================================================
 This admin machine is ready for the pack "debian". In the master's /root/fleet-setup/fleet.env:

   DEBIAN_SSH_HOST=$ACCOUNT@$ip4$( [ "${port:-22}" != 22 ] && echo ":$port" )
   DEBIAN_SSH_HOSTKEY=$hostkey
   DEBIAN_ROOT=${root:-<the talixio-debian checkout on this machine>}
   DEBIAN_SSH_KEY=<base64 -w0 of the master's private key: fleet-install.sh writes it for you>
$( [ -n "$new_key" ] && printf '\n The machines must accept the key of %s (add it to authorized_keys of the account it logs in as):\n   %s\n' "$ACCOUNT" "$new_key" )
 Check the address: it must be the one the master reaches.
==================================================================================
DONE
