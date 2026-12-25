#!/usr/bin/env bash
# Updates of the master without a terminal. Off until the person turns them on, once, as root on the master:
#
#   sudo fleet-auto button    looks for a new version every hour, installs it when the assistant's button is pressed
#   sudo fleet-auto auto      the same, and installs it by itself once no mission runs and no agent is at work
#   sudo fleet-auto off       neither
#   sudo fleet-auto           says the mode and how the last update went
#
# The master has no right to install anything. Its button (POST /api/update) drops an empty file in its own folder, which
# systemd watches as root: what is installed is always the latest published release, through fleet-update.sh (checksum, copy,
# checks, way back). Nothing is read from the request: an agent that would forge one gets an official update, no more.
# A version that failed, or that the person went back from, is not tried again until someone asks.
# What happened is written where the master may read it and not write: /var/lib/talixio-fleet/update.json.
set -euo pipefail

HERE="${FLEET_PAYLOAD:-/usr/lib/talixio-fleet}"
SETUP="${FLEET_SETUP:-/root/fleet-setup}"
EXE="${FLEET_APP:-/opt/talixio}/talixio-agent"
WANTED="${FLEET_HOME:-/var/lib/talixio}/.talixio/update-wanted"   # the same path in talixio-fleet-update.path and src/update.rs
STATUS="${FLEET_STATUS:-/var/lib/talixio-fleet/update.json}"
URL="${FLEET_URL:-https://127.0.0.1:7700}"
ACCOUNT=talixio-agent
MODE="$SETUP/auto-mode"
REFUSED="$SETUP/update-refused"
RUNNING="$SETUP/update-running"
BUSY="$SETUP/update-busy"   # written by fleet-update.sh when something at work is what stopped it
BEGUN="$SETUP/update-begun" # and when the master was stopped for the update
LOG="$SETUP/auto.log"
UNITS="talixio-fleet-update.path talixio-fleet-update.timer"

die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
fleet_update() { bash "$HERE/fleet-update.sh" "$@"; }
# in the master's folder, always under its account: root would follow a link left there
# and never for long: the clock is root's, since that account can freeze its own programs
as_account() {
    if id "$ACCOUNT" >/dev/null 2>&1; then timeout -k 5 20 runuser -u "$ACCOUNT" -- "$@"; else timeout -k 5 20 "$@"; fi
}
# take_request: true when there was one, now erased. An account turned against its machine may leave there something else than a
# file (a link it cannot read, a folder without rights): it is erased too, and if it cannot be, nobody watches that place until it is.
take_request() {
    as_account test -e "$WANTED" || as_account test -L "$WANTED" || return 1
    as_account test -L "$WANTED" || as_account chmod -R u+rwX "$WANTED" 2>/dev/null || true   # through a link: the whole disk
    as_account rm -rf "$WANTED" 2>/dev/null || true
    if as_account test -e "$WANTED" || as_account test -L "$WANTED"; then
        systemctl stop --no-block talixio-fleet-update.path || true
        BLOCKED="the button is blocked: $WANTED cannot be erased on the master"
        return 1
    fi
}
BLOCKED=""
installed() { "$EXE" --version 2>/dev/null | awk '{ print $2 }' || true; }
newer() { [ "$1" != "$2" ] && [ "$(printf '%s\n%s\n' "$1" "$2" | sort -V | tail -n 1)" = "$1" ]; }   # $1 > $2
why() {   # the first reason given in the log
    local first
    first="$(awk '/^STOP: / && !done { on = 1 } /^$/ && on { on = 0; done = 1 } on' "$LOG" | sed '1s/^STOP: //' | tr '\n' ' ')"
    case "$first" in
        ""|"apt did not finish"*) echo "the installation stopped. What happened is on the master: sudo cat $LOG" ;;
        *) echo "$first" ;;
    esac
}

# status <key>=<value>...: these change, the others stay
status() {
    install -d -m 755 "$(dirname "$STATUS")"
    python3 -I - "$STATUS" "$@" <<'PY'
import json, os, sys, time
path, *pairs = sys.argv[1:]
try:
    now = json.load(open(path, encoding="utf-8"))
except (OSError, ValueError):
    now = {}
for pair in pairs:
    key, _, value = pair.partition("=")
    now[key] = int(time.time() * 1000) if value == "@now" else "".join(c for c in value if c.isprintable()).strip()[:400]
with open(path + ".new", "w", encoding="utf-8") as f:
    json.dump(now, f)
os.chmod(path + ".new", 0o644)
os.replace(path + ".new", path)
PY
}

turn() {   # turn <button|auto|off>
    if [ "$1" = off ]; then
        # shellcheck disable=SC2086
        systemctl disable --now $UNITS
        rm -f "$MODE" "$STATUS"
        take_request || true
        echo "ok: off. By hand: sudo fleet-update"
        return 0
    fi
    [ -x "$EXE" ] || die "no master on this machine"
    take_request || true   # one left from before does not count
    [ -z "$BLOCKED" ] || die "$BLOCKED"
    echo "$1" > "$MODE"
    status mode="$1"
    # shellcheck disable=SC2086
    systemctl enable --now $UNITS
    systemctl start --no-block talixio-fleet-update.service
    if [ "$1" = auto ]; then echo "ok: a new version is installed by itself when nothing is running; the first look is now"
    else echo "ok: a new version is installed when the assistant's button is pressed (My agent team)"; fi
}

run() {   # by systemd: something was asked, or it is time to look
    local mode asked="" have want
    if take_request; then asked=1; fi   # first, whatever comes next: left there, systemd would start this again at once
    mode="$(cat "$MODE" 2>/dev/null || true)"
    [ "$mode" = button ] || [ "$mode" = auto ] || exit 0
    # a burst of requests stops the watch (the service's start limit): the hourly look starts it again
    [ -n "$BLOCKED" ] || systemctl start --no-block talixio-fleet-update.path || true
    if ! flock -n "$SETUP/update.lock" true; then
        [ -z "$asked" ] || status state=busy at=@now detail="an update is already running on the master"
        exit 0
    fi
    if [ -e "$RUNNING" ]; then
        status state=interrupted at=@now detail="an update was cut half way. On the master: sudo fleet-update --rollback --yes"
        exit 0
    fi
    if grep -q '"state": "running"' "$STATUS" 2>/dev/null; then   # nothing holds the lock: that one was stopped before it began
        status state=failed at=@now detail="the update was stopped before it changed anything"
    fi
    have="$(installed)"
    if ! want="$(fleet_update --latest 2>"$LOG")"; then
        status check_error="the latest release could not be read" checked_at=@now
        [ -z "$asked" ] || status state=failed from="$have" to= at=@now detail="the latest release could not be read: nothing was changed"
        exit 0
    fi
    status available="$want" checked_at=@now check_error="$BLOCKED"
    if ! newer "$want" "$have"; then
        [ -z "$asked" ] || status state=current from="$have" to="$have" at=@now detail=
        exit 0
    fi
    if [ -z "$asked" ]; then
        [ "$mode" = auto ] && [ "$want" != "$(cat "$REFUSED" 2>/dev/null || true)" ] || exit 0
    fi
    # an update without comparing before and after is a person's decision
    if ! curl -fsk --max-time 10 "$URL/api/health" >/dev/null 2>&1; then
        status state=failed from="$have" to="$want" at=@now detail="the master does not answer: nothing was changed. On the master: sudo fleet-check"
        exit 0
    fi
    export FLEET_UNATTENDED="${asked:+button}"
    FLEET_UNATTENDED="${FLEET_UNATTENDED:-auto}"
    rm -f "$BUSY" "$BEGUN"
    if ! fleet_update --ready > "$LOG" 2>&1; then
        status state="$(outcome)" from="$have" to="$want" at=@now detail="$(why)"
        exit 0
    fi

    status state=running from="$have" to="$want" at=@now detail=
    if fleet_update --only "$want" > "$LOG" 2>&1 && [ "$(installed)" = "$want" ]; then
        status state=updated at=@now detail=
        exit 0
    fi
    # what stopped before the master did (network, apt, a master that says nothing) may pass: looked at again in an hour
    [ ! -e "$BEGUN" ] || echo "$want" > "$REFUSED"
    status state="$(outcome)" at=@now detail="$(why)"
    exit 1   # seen in systemctl status
}

outcome() {   # what stopped it: something at work, or a failure
    if [ -e "$RUNNING" ]; then echo interrupted
    elif [ -e "$BUSY" ]; then echo busy
    else echo failed; fi
}

main() {
    case "${1:-}" in -h|--help) echo "sudo fleet-auto [button | auto | off]"; exit 0 ;; esac
    [ "$(id -u)" = 0 ] || die "run as root (sudo fleet-auto)"
    umask 022
    install -d -m 700 "$SETUP"
    case "${1:-}" in
        button|auto|off) turn "$1" ;;
        run) run ;;
        "") echo "mode: $(cat "$MODE" 2>/dev/null || echo off)"; if [ -s "$STATUS" ]; then cat "$STATUS"; echo; fi ;;
        *) echo "unknown: $1 (button, auto or off)" >&2; exit 2 ;;
    esac
}

main "$@"; exit
