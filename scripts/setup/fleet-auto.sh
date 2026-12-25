#!/usr/bin/env bash
# Updates of the master without a terminal. Off until the person turns them on, once, as root on the master:
#
#   sudo fleet-auto button    looks for a new version every hour, installs it when the assistant's button is pressed
#   sudo fleet-auto auto      the same, and installs it by itself a day after announcing it, once no mission runs and no agent
#                             is at work
#   sudo fleet-auto off       neither
#   sudo fleet-auto           says the mode and how the last update went
#
# The master has no right to install anything. Its button (POST /api/update) drops an empty file in its own folder, which
# systemd watches as root: what is installed is always the latest published release, through fleet-update.sh (checksum, copy,
# checks, way back). Nothing is read from the request: an agent that would forge one gets an official update, no more.
# A version that failed, or that the person went back from, is not tried again until someone asks.
# Releases are not signed: whoever holds the GitHub account can publish one. So « auto » gives a day's notice, counted here from the
# moment this machine first saw that very file: a version nobody published can be stopped from the assistant (POST /api/update/hold,
# another empty file), and a file replaced meanwhile starts the day again.
# What happened is written where the master may read it and not write: /var/lib/talixio-fleet/update.json.
set -euo pipefail

HERE="${FLEET_PAYLOAD:-/usr/lib/talixio-fleet}"
SETUP="${FLEET_SETUP:-/root/fleet-setup}"
EXE="${FLEET_APP:-/opt/talixio}/talixio-agent"
WANTED="${FLEET_HOME:-/var/lib/talixio}/.talixio/update-wanted"   # the same paths in talixio-fleet-update.path and src/update.rs
HOLD="${FLEET_HOME:-/var/lib/talixio}/.talixio/update-hold"
CHECK="${FLEET_HOME:-/var/lib/talixio}/.talixio/update-check"   # only look: what the hourly timer does, now
NOTICE_S="${FLEET_NOTICE_S:-86400}"   # between the announcement and the installation, in mode « auto »
STATUS="${FLEET_STATUS:-/var/lib/talixio-fleet/update.json}"
URL="${FLEET_URL:-https://127.0.0.1:7700}"
ACCOUNT=talixio-agent
MODE="$SETUP/auto-mode"
REFUSED="$SETUP/update-refused"
RUNNING="$SETUP/update-running"
BUSY="$SETUP/update-busy"   # written by fleet-update.sh when something at work is what stopped it
BEGUN="$SETUP/update-begun" # and when the master was stopped for the update
SEEN="$SETUP/update-announced"   # « version checksum moment »: what mode « auto » announced
LOG="$SETUP/auto.log"
UNITS="talixio-fleet-update.path talixio-fleet-update.timer"

die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
fleet_update() { bash "$HERE/fleet-update.sh" "$@"; }
# in the master's folder, always under its account: root would follow a link left there
# and never for long: the clock is root's, since that account can freeze its own programs
as_account() {
    if id "$ACCOUNT" >/dev/null 2>&1; then timeout -k 5 20 runuser -u "$ACCOUNT" -- "$@"; else timeout -k 5 20 "$@"; fi
}
# take_request <file>: true when there was one, now erased. An account turned against its machine may leave there something else than a
# file (a link it cannot read, a folder without rights): it is erased too, and if it cannot be, nobody watches that place until it is.
take_request() {
    as_account test -e "$1" || as_account test -L "$1" || return 1
    as_account test -L "$1" || as_account chmod -R u+rwX "$1" 2>/dev/null || true   # through a link: the whole disk
    as_account rm -rf "$1" 2>/dev/null || true
    if as_account test -e "$1" || as_account test -L "$1"; then
        systemctl stop --no-block talixio-fleet-update.path || true
        BLOCKED="the button is blocked: $1 cannot be erased on the master"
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
    if key.endswith("_at") and value.isdigit():
        now[key] = int(value)
        continue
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
        rm -f "$MODE" "$STATUS" "$SEEN"
        take_request "$WANTED" || true
        take_request "$HOLD" || true
        take_request "$CHECK" || true
        echo "ok: off. By hand: sudo fleet-update"
        return 0
    fi
    [ -x "$EXE" ] || die "no master on this machine"
    take_request "$WANTED" || true   # one left from before does not count
    take_request "$HOLD" || true
    take_request "$CHECK" || true
    [ -z "$BLOCKED" ] || die "$BLOCKED"
    echo "$1" > "$MODE"
    status mode="$1"
    forget
    # shellcheck disable=SC2086
    systemctl enable --now $UNITS
    systemctl start --no-block talixio-fleet-update.service
    if [ "$1" = auto ]; then echo "ok: a new version is announced in the assistant, then installed by itself $((NOTICE_S / 3600)) hours later when nothing is running; the first look is now"
    else echo "ok: a new version is installed when the assistant's button is pressed (My agent team)"; fi
}

# The announcement kept by root and the moment the person reads go together: a version that is no longer shown as coming is announced
# again, a full day, if it comes back (review of PR 51: seen for an hour, withdrawn, back a day later, it was installed at once).
forget() {
    rm -f "$SEEN"
    status planned_at=0
}

# announced <version>: true once it was announced long enough ago. The first time, and when its file is no longer the one announced,
# the wait starts. The moment is this machine's: the date GitHub gives is not believed.
announced() {
    local sum version="" known="" since="" now
    [ ! -s "$SEEN" ] || read -r version known since < "$SEEN" || true
    # another version took its place on the screen: the one before starts from nothing if it comes back
    if [ -n "$version" ] && [ "$version" != "$1" ]; then forget; version=""; fi
    if ! sum="$(fleet_update --to "$1" --sum 2>"$LOG")"; then
        status check_error="the checksum of $1 could not be read"   # still shown as coming, and still stoppable
        return 1
    fi
    now="$(date +%s)"
    if [ "$version" = "$1" ] && [ "$known" != "$sum" ]; then
        status state=failed from="$(installed)" to="$1" at=@now detail="the published file of $1 changed after it was announced: the wait starts again. Did you publish it?"
    fi
    if [ "$version" != "$1" ] || [ "$known" != "$sum" ] || ! [[ "$since" =~ ^[0-9]+$ ]] || [ "$since" -gt "$now" ]; then
        since="$now"
        echo "$1 $sum $since" > "$SEEN"
    fi
    status planned_at="$(((since + NOTICE_S) * 1000))"
    [ "$now" -ge $((since + NOTICE_S)) ]
}

# Put aside before anything that may fail: the version that was announced. Nothing announced, or too late: nothing to put aside.
hold() {
    local version="" have
    have="$(installed)"
    [ ! -s "$SEEN" ] || read -r version _ < "$SEEN" || true
    [ -n "$version" ] && newer "$version" "$have" || return 0
    echo "$version" > "$REFUSED"
    status state=held from="$have" to="$version" at=@now detail=
    forget
}

run() {   # by systemd: something was asked, or it is time to look
    local mode asked="" held="" have want
    # first, whatever comes next: left there, systemd would start this again at once
    if take_request "$WANTED"; then asked=1; fi
    # a stop counts even when it cannot be erased
    if as_account test -e "$HOLD" || as_account test -L "$HOLD"; then held=1; take_request "$HOLD" || true; fi
    take_request "$CHECK" || true
    mode="$(cat "$MODE" 2>/dev/null || true)"
    [ "$mode" = button ] || [ "$mode" = auto ] || exit 0
    # a burst of requests stops the watch (the service's start limit): the hourly look starts it again
    [ -n "$BLOCKED" ] || systemctl start --no-block talixio-fleet-update.path || true
    if ! flock -n "$SETUP/update.lock" true; then
        [ -z "$asked" ] || status state=busy at=@now detail="an update is already running on the master"
        exit 0
    fi
    if [ -n "$held" ] && [ "$mode" = auto ]; then hold; asked=""; fi   # asked and stopped at once: stopped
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
        forget
        [ -z "$asked" ] || status state=current from="$have" to="$have" at=@now detail=
        exit 0
    fi
    if [ -z "$asked" ]; then
        if [ "$mode" != auto ] || [ "$want" = "$(cat "$REFUSED" 2>/dev/null || true)" ]; then forget; exit 0; fi
        announced "$want" || exit 0
    fi
    # an update without comparing before and after is a person's decision
    if ! curl -fsk --max-time 10 "$URL/api/health" >/dev/null 2>&1; then
        status state=failed from="$have" to="$want" at=@now detail="the master does not answer: nothing was changed. On the master: sudo fleet-check"
        exit 0
    fi
    export FLEET_UNATTENDED="${asked:+button}"
    FLEET_UNATTENDED="${FLEET_UNATTENDED:-auto}"
    # the button too: what the person read about is what they get
    FLEET_ANNOUNCED_SUM="$(awk -v v="$want" '$1 == v { print $2 }' "$SEEN" 2>/dev/null || true)"
    export FLEET_ANNOUNCED_SUM
    rm -f "$BUSY" "$BEGUN"
    if ! fleet_update --ready > "$LOG" 2>&1; then
        status state="$(outcome)" from="$have" to="$want" at=@now detail="$(why)"
        exit 0
    fi

    status state=running from="$have" to="$want" at=@now detail=
    if fleet_update --to "$want" > "$LOG" 2>&1 && [ "$(installed)" = "$want" ]; then
        status state=updated at=@now detail=
        forget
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
