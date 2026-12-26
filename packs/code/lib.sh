# Shared by the commands of the "code" pack. Sourced, never run.
# Chooses the Docker where sessions run (the operator says, with the secret CODE_SSH_KEY: a
# private key for another machine over ssh, or the word "this-machine"), and checks the project.
set -euo pipefail
export PATH=/usr/local/bin:/usr/bin:/bin LC_ALL=C
unset DOCKER_HOST DOCKER_CONTEXT DOCKER_BUILDKIT BUILDKIT_PROGRESS DOCKER_TLS_VERIFY DOCKER_CERT_PATH DOCKER_DEFAULT_PLATFORM

die() { echo "$ME: $*" >&2; exit 1; }
# tests only: a stand-in for docker (tests/code_start.rs). The master never passes this variable to a
# command (spawn::SAFE_ENV clears the environment), so neither an agent nor a model can set it.
DOCKER_BIN=docker
if [ -n "${TALIXIO_CODE_DOCKER:-}" ]; then DOCKER_BIN="$TALIXIO_CODE_DOCKER"; docker() { "$DOCKER_BIN" "$@"; }; fi
# letters of every language stay; what drives a terminal, turns the text around or cannot be seen becomes « ? »
INVISIBLE=$'s/\302[\200-\237\255]/?/g; s/\315\217/?/g; s/\330\234/?/g; s/\341\205[\237\240]/?/g; s/\341\236[\264\265]/?/g; s/\341\240[\213-\217]/?/g'
INVISIBLE+=$'; s/\342\200[\213-\217\250-\256]/?/g; s/\342\201[\240-\257]/?/g; s/\342\240\200/?/g; s/\343\205\244/?/g'
INVISIBLE+=$'; s/\357\270[\200-\216]/?/g; s/\357\273\277/?/g; s/\357\276\240/?/g; s/\357\277[\271-\273]/?/g; s/\363\240[\200-\207][\200-\277]/?/g'
plain() { tr -c '\11\12\40-\176\200-\377' '?' | sed "$INVISIBLE"; }

case "${TALIXIO_AGENT:-}" in /*) ;; *) die "this command is run by an agent of a Talixio Agent Network, not by hand" ;; esac
# a time limit on what waits for Docker; a machine without GNU timeout (macOS) runs it without one
if timeout --foreground 1 true 2>/dev/null; then limited() { timeout --foreground "$@"; }
elif command -v timeout >/dev/null; then limited() { timeout "$@"; }
else limited() { shift; "$@"; }; fi
command -v docker >/dev/null || die "the docker command is not installed here"

find "${TMPDIR:-/tmp}" -maxdepth 1 -name 'talixio-code.*' -user "$(id -u)" -mmin +30 -exec rm -rf {} + 2>/dev/null || true
work="$(mktemp -d "${TMPDIR:-/tmp}/talixio-code.XXXXXXXX")"
agent_pid=""; disposable=""
cleanup() {
    [ -z "$disposable" ] || docker rm --force --volumes "$disposable" >/dev/null 2>&1 || true
    [ -z "$agent_pid" ] || kill "$agent_pid" 2>/dev/null || true
    rm -rf "$work"
}
trap cleanup EXIT
mkdir "$work/cfg" "$work/bin"
export DOCKER_CONFIG="$work/cfg"

if [ "${CODE_SSH_KEY:-}" = this-machine ]; then
    unset CODE_SSH_KEY
    where="this machine's Docker"
elif [ -n "${CODE_SSH_KEY:-}" ]; then
    command -v ssh >/dev/null || die "the ssh command is not installed here"
    there="${CODE_SSH_HOST:-}"; hostkey="${CODE_SSH_HOSTKEY:-}"
    # CODE_SSH_HOST may name a host to go through, after a comma: the sessions machine has no address the master
    # can reach (a container behind its Proxmox host). CODE_SSH_HOSTKEY then holds both host keys, in that order.
    hop=""; hopkey=""
    case "$there" in *,*) hop="${there#*,}"; there="${there%%,*}" ;; esac
    case "$hostkey" in *,*) hopkey="${hostkey#*,}"; hostkey="${hostkey%%,*}" ;; esac
    target='^([a-z_][a-z0-9_-]{0,31})@([A-Za-z0-9][A-Za-z0-9.-]{0,252})(:([0-9]{1,5}))?$'
    # a key of 40 to 1000 characters: the bound is checked apart, macOS regex repeats stop at 255 (RE_DUP_MAX)
    keyform='^(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp(256|384|521))\ [A-Za-z0-9+/=]{40,}$'
    [[ "$there" =~ $target ]] || die "CODE_SSH_HOST must be user@host or user@host:port (then, if the master goes through another host: ,user@host[:port])"
    user="${BASH_REMATCH[1]}"; host="${BASH_REMATCH[2]}"; port="${BASH_REMATCH[4]:-22}"
    [ "${#hostkey}" -le 1030 ] && [[ "$hostkey" =~ $keyform ]] || die "CODE_SSH_HOSTKEY must be the public key of that machine (\"ssh-ed25519 AAAA...\")"
    if [ -n "$hop" ]; then
        [[ "$hop" =~ $target ]] || die "the host to go through, after the comma of CODE_SSH_HOST, must be user@host or user@host:port"
        hopuser="${BASH_REMATCH[1]}"; hophost="${BASH_REMATCH[2]}"; hopport="${BASH_REMATCH[4]:-22}"
        [ "${#hopkey}" -le 1030 ] && [[ "$hopkey" =~ $keyform ]] || die "CODE_SSH_HOSTKEY must then hold the key of the host to go through too, after a comma"
    elif [ -n "$hopkey" ]; then
        die "CODE_SSH_HOSTKEY holds two keys but CODE_SSH_HOST names no host to go through"
    fi
    ( umask 077; printf '%s' "$CODE_SSH_KEY" | base64 -d > "$work/key" 2>/dev/null ) || die "CODE_SSH_KEY must be the private key file encoded with base64 on one line"
    unset CODE_SSH_KEY
    known() { if [ "$2" = 22 ]; then printf '%s %s\n' "$1" "$3"; else printf '[%s]:%s %s\n' "$1" "$2" "$3"; fi; }
    ( umask 077
      { known "$host" "$port" "$hostkey"; [ -z "$hop" ] || known "$hophost" "$hopport" "$hopkey"; } > "$work/known"
      {
        # the host to go through first, under a name of its own, and itself reached directly
        [ -z "$hop" ] || printf 'Host talixio-code-hop\n  HostName %s\n  User %s\n  Port %s\n  ProxyJump none\n' \
            "$hophost" "$hopuser" "$hopport"
        printf 'Host *\n'
        [ -z "$hop" ] || printf '  ProxyJump talixio-code-hop\n'
        printf '  IdentityFile %s\n  IdentitiesOnly yes\n  UserKnownHostsFile %s\n  GlobalKnownHostsFile /dev/null\n  StrictHostKeyChecking yes\n  BatchMode yes\n  ForwardAgent no\n  ForwardX11 no\n  ClearAllForwardings yes\n  ConnectTimeout 20\n  ServerAliveInterval 30\n  LogLevel ERROR\n' "$work/key" "$work/known"
      } > "$work/ssh_config"
      printf '#!/bin/bash\nexec /usr/bin/ssh -F %q "$@"\n' "$work/ssh_config" > "$work/bin/ssh"
      chmod 700 "$work/bin/ssh" )
    export PATH="$work/bin:$PATH" DOCKER_HOST="ssh://$user@$host:$port"
    where="the machine the operator chose"
else
    die "the operator has not said where code sessions run for your role (secret CODE_SSH_KEY of this command): this is for the operator, not for you"
fi
limited 40 "$DOCKER_BIN" version --format '{{.Server.Version}}' > /dev/null 2>&1 || die "Docker on $where does not answer: this is for the operator, not for you"

# the pack's version names its image: a session never runs in an image of another release
here="$(cd "$(dirname "$(readlink -f "$0")")" && pwd -P)"
version="$(sed -n 's/^version = "\([0-9a-z.-]*\)"$/\1/p' "$here/pack.toml" | head -n 1)"
[ -n "$version" ] || die "the pack's version cannot be read"
image="talixio-code:$version"
DEFAULT_BRANCH="@"   # in the label of an open session: it was started from no branch in particular
KEPT=3   # an open session that ended with work the forge did not get (ONLY_HERE in session.sh): its container is not thrown away

# A session id: what code-start printed, and nothing else.
session_id() {
    [[ "$1" =~ ^cs-[0-9a-f]{12}$ ]] || die "a session id looks like cs-0123456789ab (code-start prints it)"
}

has_image() {
    [ "$(docker image inspect --format '{{index .Config.Labels "talixio.code-image"}}' "$image" 2>/dev/null)" = "$version" ] || die "no image $image on $where: run code-image first"
}

# max_parallel: how many containers of a kind run at once on that Docker (CODE_MAX_PARALLEL). Sets $parallel.
max_parallel() { parallel="${CODE_MAX_PARALLEL:-2}"; [[ "$parallel" =~ ^[1-9]$|^1[0-6]$ ]] || parallel=2; }

# new_container <docker option…>: makes, without starting it, a container of the pack's image, with the capabilities the
# session script needs and nothing else. $netcap comes from way_out. Sets $container.
# /tmp takes programs: Claude Code writes its scripts there and starts them, and /work and its home take some already.
MEMORY=4g
new_container() {
    container="$(docker create --init --cap-drop=ALL --cap-add=CHOWN --cap-add=SETUID --cap-add=SETGID --cap-add=FOWNER --cap-add=DAC_OVERRIDE ${netcap[@]+"${netcap[@]}"} \
        --security-opt=no-new-privileges --pids-limit=1024 --memory="$MEMORY" --memory-swap="$MEMORY" --cpus=2 \
        --label talixio.code-started="$(date +%s)" --tmpfs=/tmp:exec,nosuid,nodev "$@" --pull=never "$image" 2>"$work/err")" || {
        tail -n 5 "$work/err" | cut -c1-300 | plain >&2; die "the container could not be created"; }
    [[ "$container" =~ ^[0-9a-f]{12,64}$ ]] || die "unexpected answer from docker"
}
