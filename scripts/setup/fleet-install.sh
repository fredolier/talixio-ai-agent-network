#!/usr/bin/env bash
# The whole installation of the agent team in one command, from a Linux machine of yours that reaches the new VMs
# over ssh as root (the fleet's talixio-debian admin machine is a good place). It runs, in order and over ssh, the
# scripts next to it: fleet-master.sh on the master, fleet-sessions-host.sh on the code sessions' machine, and
# optionally fleet-admin-host.sh on the admin machine; it writes the master's fleet.env from what they print, then
# runs fleet-secrets.sh and fleet-check.sh there. Running it again is safe: each script is.
#
#   bash fleet-install.sh --master root@192.168.1.20 --sessions root@203.0.113.7
#        [--admin local | --admin root@192.168.1.30]   the pack "debian", from this admin machine
#        [--admin-root /srv/talixio-debian]    its talixio-debian checkout (found in the usual places otherwise)
#        [--admin-like alice]                  whose talixio-cli settings to copy there (local: you)
#        [--admin-key /home/alice/.ssh/id_ed25519]  reuse that key to reach the machines (otherwise a new key, to deploy)
#        [--projects 'demo=https://github.com/me/demo;site=https://github.com/me/site']
#        [--from auto | --from 198.51.100.4]   sessions' machine: the master's key accepted from that address only
#                                              (auto: the master's public address, as api.ipify.org sees it)
#        [--from-source]                       build the master from the branch, instead of a release
#        [--jump root@proxmox.example.org]     reach the master through that host (a VM without a public address,
#                                              behind its Proxmox host): ssh -J. The assistant gets the master's own
#                                              address, which it reaches on the same private network
#        [--sessions-jump root@proxmox2.example.org]  the sessions' machine has no address the master reaches (a
#                                              container behind its Proxmox host): this script reaches it through that
#                                              host, and fleet-jump-host.sh there lets the master's key open ssh to
#                                              that machine alone (account fleet-jump, no shell). --from then filters
#                                              the master's address on that host
#
# A private repository: TALIXIO_GITHUB_TOKEN, a fine-grained token with Contents: Read on it alone. The scripts are then
# read through GitHub's API, and the token goes to the master on standard input (fleet-master.sh reads the release).
# The git token and the Claude Code token are asked for (hidden) unless FLEET_GIT_TOKEN / FLEET_CLAUDE_TOKEN are set;
# leave them empty to give them later. They travel only inside ssh, on standard input, never on a command line.
# What stays by hand at the end: a model provider on the master's web page, « run code-image », and three values in
# the assistant (printed).
set -euo pipefail

HERE="$(cd "$(dirname "$0")" && pwd)"
REPO="${TALIXIO_REPO:-fredolier/talixio-ai-agent-network}"   # owner/name
BRANCH="${FLEET_BRANCH:-main}"
RAW="https://raw.githubusercontent.com/$REPO/$BRANCH/scripts/setup"
SCRIPTS=(fleet-master.sh fleet-sessions-host.sh fleet-live-login.sh fleet-jump-host.sh fleet-admin-host.sh fleet-secrets.sh fleet-check.sh fleet-measure.sh fleet-update.sh fleet-auto.sh fleet.env.example)
jump="" sjump="" master="" sessions="" admin="" admin_root="" admin_like="" admin_key="" projects="" from="" from_source=""
while [ $# -gt 0 ]; do
    case "$1" in
        --master) master="${2:-}"; shift 2 ;;
        --jump) jump="${2:-}"; shift 2 ;;
        --sessions-jump) sjump="${2:-}"; shift 2 ;;
        --sessions) sessions="${2:-}"; shift 2 ;;
        --admin) admin="${2:-}"; shift 2 ;;
        --admin-root) admin_root="${2:-}"; shift 2 ;;
        --admin-like) admin_like="${2:-}"; shift 2 ;;
        --admin-key) admin_key="${2:-}"; shift 2 ;;
        --projects) projects="${2:-}"; shift 2 ;;
        --from) from="${2:-}"; shift 2 ;;
        --from-source) from_source="--from-source"; shift ;;
        -h|--help) sed -n '2,/^set /p' "$0" | sed '$d'; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done
say() { printf '\n######## %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
target='^[a-z_][a-z0-9_-]{0,31}@[A-Za-z0-9][A-Za-z0-9.:-]{0,252}$'
[[ "$master" =~ $target ]] || die "--master user@address (root@192.168.1.20)"
[[ "$sessions" =~ $target ]] || die "--sessions user@address (root@203.0.113.7)"
[ -z "$jump" ] || [[ "$jump" =~ $target ]] || die "--jump user@address (root@proxmox.example.org)"
[ -z "$sjump" ] || [[ "$sjump" =~ $target ]] || die "--sessions-jump user@address (root@proxmox2.example.org)"
[ -z "$admin" ] || [ "$admin" = local ] || [[ "$admin" =~ $target ]] || die "--admin local, or user@address"
[ -z "$from" ] || [ "$from" = auto ] || [[ "$from" =~ ^[0-9a-fA-F.:/]{3,45}$ ]] || die "--from auto, or an IP address"
[ -z "$admin_root" ] || [[ "$admin_root" =~ ^/[A-Za-z0-9/._-]+$ ]] || die "--admin-root: an absolute path"
[ -z "$admin_like" ] || [[ "$admin_like" =~ ^[a-z_][a-z0-9_-]{0,31}$ ]] || die "--admin-like: an account name"
[ -z "$admin_key" ] || [[ "$admin_key" =~ ^/[A-Za-z0-9/._-]+$ ]] || die "--admin-key: an absolute path"
[[ "$projects" != *$'\n'* ]] || die "--projects: one line"
[[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] && [[ "$REPO" != *..* ]] || die "TALIXIO_REPO: owner/name"
[[ "$BRANCH" =~ ^[A-Za-z0-9_./-]+$ ]] && [[ "$BRANCH" != *..* ]] || die "FLEET_BRANCH: a branch name"
command -v ssh >/dev/null && command -v scp >/dev/null || die "ssh and scp are needed here"
host_of() { local h="${1#*@}"; echo "${h%%:*}"; }

# One ssh connection per machine, reused (a password, if any, is asked once); the host key is checked the usual way.
CTL="$(mktemp -d)"; trap 'for h in "$master" "$sessions" "$sjump" "$admin"; do [ -n "$h" ] && [ "$h" != local ] && ssh -o ControlPath="$CTL/%C" -O exit "$h" 2>/dev/null || true; done; rm -rf "$CTL"' EXIT
SSHO=(-o ControlMaster=auto -o ControlPath="$CTL/%C" -o ControlPersist=15m -o ServerAliveInterval=30)
# the master through --jump, the sessions' machine through --sessions-jump
via() {
    if [ -n "$jump" ] && [ "$1" = "$master" ]; then printf '%s\n' -o "ProxyJump=$jump"
    elif [ -n "$sjump" ] && [ "$1" = "$sessions" ]; then printf '%s\n' -o "ProxyJump=$sjump"; fi
    true
}
on() { local h="$1"; shift; local j; mapfile -t j < <(via "$h"); ssh "${SSHO[@]}" "${j[@]}" "$h" "$@"; }
# as_root <host> [keep]: keep = sudo passes on the read token and the repository (sudo drops the environment otherwise)
as_root() { [ "${1%%@*}" = root ] && echo "bash" || { [ "${2:-}" = keep ] && echo "sudo --preserve-env=TALIXIO_GITHUB_TOKEN,TALIXIO_REPO,FLEET_BRANCH bash" || echo "sudo bash"; }; }

say "0. The scripts"
work="$(mktemp -d)"
for f in "${SCRIPTS[@]}"; do
    if [ -f "$HERE/$f" ]; then cp "$HERE/$f" "$work/$f"
    elif [ -n "${TALIXIO_GITHUB_TOKEN:-}" ]; then
        (umask 077 && printf 'Authorization: Bearer %s\n' "$TALIXIO_GITHUB_TOKEN" > "$CTL/github-auth")
        curl -fsSL -H @"$CTL/github-auth" -H 'Accept: application/vnd.github.raw' -o "$work/$f" \
            "https://api.github.com/repos/$REPO/contents/scripts/setup/$f?ref=$BRANCH" || die "cannot fetch $f (does the token read $REPO?)"
    else curl -fsSL "$RAW/$f" -o "$work/$f" || die "cannot fetch $f"; fi
done
echo "ok: ${SCRIPTS[*]}"

say "1. Logging in to each machine"
for h in "$master" "$sessions" ${sjump:+"$sjump"} ${admin:+$( [ "$admin" != local ] && echo "$admin")}; do
    on "$h" true || die "cannot log in to $h"   # asks, the first time, to check its host key (and its password)
    mapfile -t j < <(via "$h")
    if ! ssh -o ControlPath=none "${j[@]}" -o BatchMode=yes -o ConnectTimeout=10 "$h" true 2>/dev/null; then
        # fleet-sessions-host.sh turns password logins off: your key goes there first, so that you can still log in after
        [ -f "$HOME/.ssh/id_ed25519.pub" ] || ssh-keygen -q -t ed25519 -N '' -f "$HOME/.ssh/id_ed25519"
        on "$h" 'umask 077; mkdir -p "$HOME/.ssh"; k="$(cat)"; grep -qxF "$k" "$HOME/.ssh/authorized_keys" 2>/dev/null || echo "$k" >> "$HOME/.ssh/authorized_keys"' < "$HOME/.ssh/id_ed25519.pub"
        echo "your key ($HOME/.ssh/id_ed25519.pub) now logs in to $h"
    fi
    on "$h" 'install -d -m 700 "$HOME/fleet-setup-scripts"'
    scp -q -o ControlPath="$CTL/%C" "${j[@]}" "$work"/* "$h:fleet-setup-scripts/"
    echo "ok: $h"
done

say "2. The master ($master)"
# the read token, if any, on standard input: never on a command line, here or there
printf '%s\n' "${TALIXIO_GITHUB_TOKEN:-}" | on "$master" "cd fleet-setup-scripts && IFS= read -r t && TALIXIO_GITHUB_TOKEN=\"\$t\" TALIXIO_REPO='$REPO' FLEET_BRANCH='$BRANCH' $(as_root "$master" keep) fleet-master.sh $from_source"
sudo_m="$( [ "${master%%@*}" = root ] || echo sudo )"
pub="$(on "$master" "$sudo_m cat /root/fleet-setup/fleet-code.pub")"
# the whole line, by pattern: it is put between quotes in root's commands on the other machines
keyline='^ssh-ed25519\ [A-Za-z0-9+/=]{60,}(\ [A-Za-z0-9@._-]+)?$'
[[ "$pub" =~ $keyline ]] || die "no key from the master (or not a plain ssh-ed25519 line)"

say "3. The code sessions' machine ($sessions)"
if [ "$from" = auto ]; then
    from="$(on "$master" 'curl -fsS --max-time 10 https://api.ipify.org' || true)"
    [[ "$from" =~ ^[0-9a-fA-F.:]{3,45}$ ]] || die "could not learn the master's public address: give --from <address>"
    echo "the master leaves from $from"
fi
sfrom="$from"
if [ -n "$sjump" ]; then
    # the master arrives through the jump host: the sessions' machine sees that host's own address on their network
    sfrom="$( { on "$sjump" "ip -4 route get $(host_of "$sessions")" || true; } | awk '{ for (i = 1; i < NF; i++) if ($i == "src" && !s) { print $(i + 1); s = 1 } }')"
    [[ "$sfrom" =~ ^[0-9.]{7,15}$ ]] || die "$sjump has no route to $(host_of "$sessions") (ip -4 route get, from iproute2)"
fi
out="$(on "$sessions" "cd fleet-setup-scripts && $(as_root "$sessions") fleet-sessions-host.sh '$pub' ${sfrom:+--from $sfrom}")"
printf '%s\n' "$out"
hostkey="$(printf '%s\n' "$out" | sed -n 's/^ *CODE_SSH_HOSTKEY=//p')"
parallel="$(printf '%s\n' "$out" | sed -n 's/^ *CODE_MAX_PARALLEL=\([0-9]*\).*/\1/p')"
sport="$(printf '%s\n' "$out" | sed -n 's/^ *CODE_SSH_HOST=[^:]*\(:[0-9]*\)$/\1/p')"
[ -n "$hostkey" ] || die "the sessions' machine did not print its host key"
# the address you reached it at, rather than the first address it lists (a VM behind NAT lists its private one)
code_host="fleet@$(host_of "$sessions")$sport"
if [ -n "$sjump" ]; then
    say "3b. The host the master goes through ($sjump)"
    out="$(on "$sjump" "cd fleet-setup-scripts && $(as_root "$sjump") fleet-jump-host.sh '$pub' --to $(host_of "$sessions")$sport ${from:+--from $from}")"
    printf '%s\n' "$out"
    jhostkey="$(printf '%s\n' "$out" | sed -n 's/^ *CODE_SSH_HOSTKEY=<as before>,//p')"
    jport="$(printf '%s\n' "$out" | sed -n 's/^ *CODE_SSH_HOST=.*>\(:[0-9]*\)$/\1/p')"
    [ -n "$jhostkey" ] || die "$sjump did not print its host key"
    code_host="$code_host,fleet-jump@$(host_of "$sjump")$jport"
    hostkey="$hostkey,$jhostkey"
fi

debian=()
if [ -n "$admin" ]; then
    say "4. The admin machine (${admin})"
    on "$master" "$sudo_m sh -c '[ -f /root/fleet-setup/debian-key ] || ssh-keygen -q -t ed25519 -N \"\" -C fleet-debian@\$(hostname) -f /root/fleet-setup/debian-key'"
    dpub="$(on "$master" "$sudo_m cat /root/fleet-setup/debian-key.pub")"
    [[ "$dpub" =~ $keyline ]] || die "no admin key from the master (or not a plain ssh-ed25519 line)"
    if [ "$admin" = local ]; then
        out="$(cd "$work" && sudo bash fleet-admin-host.sh "$dpub" ${admin_root:+--root "$admin_root"} ${admin_like:+--like "$admin_like"} ${admin_key:+--key "$admin_key"})"
        printf '%s\n' "$out"
        admin_addr="$(hostname -I | awk '{ print $1 }')"
    else
        out="$(on "$admin" "cd fleet-setup-scripts && $(as_root "$admin") fleet-admin-host.sh '$dpub'${admin_root:+ --root $admin_root}${admin_like:+ --like $admin_like}${admin_key:+ --key $admin_key}")"
        printf '%s\n' "$out"
        admin_addr="$(host_of "$admin")"
    fi
    dhostkey="$(printf '%s\n' "$out" | sed -n 's/^ *DEBIAN_SSH_HOSTKEY=//p')"
    droot="$(printf '%s\n' "$out" | sed -n 's/^ *DEBIAN_ROOT=\(\/.*\)$/\1/p')"
    dport="$(printf '%s\n' "$out" | sed -n 's/^ *DEBIAN_SSH_HOST=[^:]*\(:[0-9]*\)$/\1/p')"
    [ -n "$dhostkey" ] || die "the admin machine did not print its host key"
    debian=(DEBIAN_SSH_HOST "fleet@$admin_addr$dport" DEBIAN_SSH_HOSTKEY "$dhostkey")
    [ -z "$droot" ] || debian+=(DEBIAN_ROOT "$droot")
fi

say "5. The tokens"
git_token="${FLEET_GIT_TOKEN:-}" claude_token="${FLEET_CLAUDE_TOKEN:-}"
if [ -z "$git_token" ] && [ -t 0 ]; then read -r -s -p "Git token that pushes branches only (github_pat_…, empty: later): " git_token; echo; fi
if [ -z "$claude_token" ] && [ -t 0 ]; then read -r -s -p "Claude Code token (claude setup-token, empty: later): " claude_token; echo; fi

say "6. The master's fleet.env"
example="$(on "$master" 'echo "$HOME/fleet-setup-scripts/fleet.env.example"')"
# Merges name/value pairs (one per line, on standard input) into /root/fleet-setup/fleet.env, kept 0600; a value
# "@/root/fleet-setup/<file>" stands for that file in base64 (the debian key never leaves the master).
MERGE='
import base64, os, re, sys
path = "/root/fleet-setup/fleet.env"
lines = open(path if os.path.exists(path) else sys.argv[1], encoding="utf-8").read().splitlines()
words = sys.stdin.read().split("\n")
given = {}
for k, v in zip(words[0::2], words[1::2]):
    if not re.fullmatch(r"[A-Z][A-Z0-9_]{1,40}", k) or "\r" in v:
        sys.exit("STOP: bad setting " + k)
    if re.fullmatch(r"@/root/fleet-setup/[a-z0-9-]+", v):
        v = base64.b64encode(open(v[1:], "rb").read()).decode()
    given[k] = v
out, seen = [], set()
for line in lines:
    m = re.match(r"([A-Z][A-Z0-9_]*)=", line)
    if m and m.group(1) in given:
        line = m.group(1) + "=" + given[m.group(1)]
        seen.add(m.group(1))
    out.append(line)
out += [k + "=" + v for k, v in given.items() if k not in seen]
fd = os.open(path + ".new", os.O_WRONLY | os.O_CREAT | os.O_TRUNC, 0o600)
with os.fdopen(fd, "w", encoding="utf-8") as f:
    f.write("\n".join(out) + "\n")
os.replace(path + ".new", path)
shown = sorted(k for k in given if not re.search("TOKEN|_SSH_KEY$", k))
print("ok: " + path + ": " + ", ".join(shown) + (" and the secrets given" if len(shown) < len(given) else ""))
'
# name, value pairs on standard input, one per line; an empty value keeps what fleet.env already holds
{
    printf '%s\n%s\n' CODE_SSH_HOST "$code_host" CODE_SSH_HOSTKEY "$hostkey"
    [ -z "$parallel" ] || printf '%s\n%s\n' CODE_MAX_PARALLEL "$parallel"
    [ -z "$projects" ] || printf '%s\n%s\n' CODE_PROJECTS "$projects"
    [ -z "$git_token" ] || printf '%s\n%s\n' CODE_GIT_TOKEN "$git_token"
    [ -z "$claude_token" ] || printf '%s\n%s\n' CODE_CLAUDE_TOKEN "$claude_token"
    for ((i = 0; i < ${#debian[@]}; i += 2)); do printf '%s\n%s\n' "${debian[$i]}" "${debian[$((i + 1))]}"; done
    [ ${#debian[@]} -eq 0 ] || printf '%s\n%s\n' DEBIAN_SSH_KEY "@/root/fleet-setup/debian-key"
} | on "$master" "$sudo_m python3 -I -c $(printf %q "$MERGE") $(printf %q "$example")"

say "7. Secrets and checks on the master"
if on "$master" "$sudo_m sh -c 'grep -q \"^CODE_GIT_TOKEN=.\" /root/fleet-setup/fleet.env && grep -q \"^CODE_CLAUDE_TOKEN=.\" /root/fleet-setup/fleet.env && grep -q \"^CODE_PROJECTS=.\" /root/fleet-setup/fleet.env'"; then
    on "$master" "cd fleet-setup-scripts && $(as_root "$master") fleet-secrets.sh"
    on "$master" "cd fleet-setup-scripts && $(as_root "$master") fleet-check.sh" || echo "(fleet-check found what is left to do: see above)"
    secrets_done=1
else
    echo "the git token, the Claude Code token or the projects are still missing: run this script again with them,"
    echo "or fill /root/fleet-setup/fleet.env on the master, then: sudo bash fleet-secrets.sh && sudo bash fleet-check.sh"
    secrets_done=0
fi

maddr="$(host_of "$master")"
token="$(on "$master" "$sudo_m cat /root/fleet-setup/assistant-token")"
fp="$(on "$master" "$sudo_m cat /var/lib/talixio/.talixio/tls-fingerprint" | tr -d ' \n')"
cat <<DONE

==================================================================================
 The agent team is installed. What is left, by hand:

 1. The master's web page: https://$maddr:7700   (its sign-in token: ssh ${jump:+-J $jump }$master sudo cat /var/lib/talixio/.talixio/api-token)
$( [ -z "$jump" ] || echo "    From your own machine, through the jump host: ssh -N -J $jump -L 7700:$maddr:7700 $master, then https://localhost:7700" )
    Models: connect a model provider. Then, in its chat: « run code-image ».
 2. In the assistant: Settings → Connected accounts → My agent team
      Agent team address              https://$maddr:7700
      Agent team token                $token
      Master certificate fingerprint  $fp
$( [ "$secrets_done" = 1 ] || echo " 3. The tokens and projects: run this script again with --projects and the two tokens." )
 Then on the master, until « All good »:  sudo bash ~/fleet-setup-scripts/fleet-check.sh
==================================================================================
DONE
