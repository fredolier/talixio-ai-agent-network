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
plain() { tr -c '\11\12\40-\176' '?'; }

case "${TALIXIO_AGENT:-}" in /*) ;; *) die "this command is run by an agent of a Talixio Agent Network, not by hand" ;; esac
# a time limit on what waits for Docker; a machine without GNU timeout (macOS) runs it without one
if timeout --foreground 1 true 2>/dev/null; then limited() { timeout --foreground "$@"; }
elif command -v timeout >/dev/null; then limited() { timeout "$@"; }
else limited() { shift; "$@"; }; fi
command -v docker >/dev/null || die "the docker command is not installed here"

find "${TMPDIR:-/tmp}" -maxdepth 1 -name 'talixio-code.*' -user "$(id -u)" -mmin +30 -exec rm -rf {} + 2>/dev/null || true
work="$(mktemp -d "${TMPDIR:-/tmp}/talixio-code.XXXXXXXX")"
agent_pid=""
cleanup() {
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
    [[ "$there" =~ ^([a-z_][a-z0-9_-]{0,31})@([A-Za-z0-9][A-Za-z0-9.-]{0,252})(:([0-9]{1,5}))?$ ]] || die "CODE_SSH_HOST must be user@host or user@host:port"
    user="${BASH_REMATCH[1]}"; host="${BASH_REMATCH[2]}"; port="${BASH_REMATCH[4]:-22}"
    [[ "$hostkey" =~ ^(ssh-ed25519|ssh-rsa|ecdsa-sha2-nistp(256|384|521))\ [A-Za-z0-9+/=]{40,1000}$ ]] || die "CODE_SSH_HOSTKEY must be the public key of that machine (\"ssh-ed25519 AAAA...\")"
    ( umask 077; printf '%s' "$CODE_SSH_KEY" | base64 -d > "$work/key" 2>/dev/null ) || die "CODE_SSH_KEY must be the private key file encoded with base64 on one line"
    unset CODE_SSH_KEY
    ( umask 077
      if [ "$port" = 22 ]; then printf '%s %s\n' "$host" "$hostkey"; else printf '[%s]:%s %s\n' "$host" "$port" "$hostkey"; fi > "$work/known"
      printf 'Host *\n  IdentityFile %s\n  IdentitiesOnly yes\n  UserKnownHostsFile %s\n  GlobalKnownHostsFile /dev/null\n  StrictHostKeyChecking yes\n  BatchMode yes\n  ForwardAgent no\n  ForwardX11 no\n  ClearAllForwardings yes\n  ConnectTimeout 20\n  ServerAliveInterval 30\n  LogLevel ERROR\n' "$work/key" "$work/known" > "$work/ssh_config"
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

# A session id: what code-start printed, and nothing else.
session_id() {
    [[ "$1" =~ ^cs-[0-9a-f]{12}$ ]] || die "a session id looks like cs-0123456789ab (code-start prints it)"
}
