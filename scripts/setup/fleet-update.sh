#!/usr/bin/env bash
# Updates the master of an agent team, a Debian package (talixio-fleet) since 0.58.0. Where the machine reads a package
# repository that has it, `apt update && apt upgrade` is enough. Without one, as root on the master:
#
#   sudo fleet-update                 downloads the latest release's package, checks it, and installs it with apt
#   sudo fleet-update --check         says whether there is a newer version, changes nothing
#   sudo fleet-update --rollback      back to the version before the last update, by hand
#   sudo fleet-update --force         even while missions are running (they would be cut)
#   sudo fleet-update --to 0.72.0 [--sha256 <the package's>] [--when-idle]
#                                     that version and no other, for a tool that decides which one this machine has: with
#                                     --sha256, no other file is installed; with --when-idle, nothing starts while an agent is
#                                     at work. Exit code 75: something is at work, nothing was changed, ask again later.
#   sudo fleet-auto button|auto|off   updates without this terminal, off until asked for: fleet-auto.sh
#
# On a machine that has no package yet, a new one or one set up by fleet-master.sh before 0.58.0:
#   curl -fsSL https://raw.githubusercontent.com/fredolier/talixio-ai-agent-network/main/scripts/setup/fleet-update.sh | sudo bash
#
# However the package arrives, its installation runs this script (--from-package), which does, in order: a copy of what
# the master has now (executable, packs, configuration, state) to /root/fleet-setup/previous; fleet-master.sh, which puts
# the new version in place; the secrets that were in order, confirmed for the new commands; the sessions' image, built if
# its version changed; fleet-check.sh. If a step fails, or if fleet-check.sh finds something that was fine before,
# everything is put back and apt reports the failure. Nothing starts while a mission is running. The work goes on if the
# connection drops: its log is /root/fleet-setup/update.log.
# FLEET_UNATTENDED=button|auto (fleet-auto.sh, through apt): nobody is looking, so never without the checks of before and after,
# and with « auto » never while an agent is at work. FLEET_ANNOUNCED_SUM: the checksum it announced, the only one it accepts
# (--sha256 sets it too).
# A private repository: TALIXIO_GITHUB_TOKEN (Contents: Read), with sudo --preserve-env.
set -euo pipefail

REPO="${TALIXIO_REPO:-fredolier/talixio-ai-agent-network}"
SETUP="${FLEET_SETUP:-/root/fleet-setup}"
APP="${FLEET_APP:-/opt/talixio}"
CONFIG="${FLEET_CONFIG:-/etc/talixio/talixio.toml}"   # /etc/talixio is shared with other Talixio programs: this file only
HOME_DIR="${FLEET_HOME:-/var/lib/talixio}"
UNITS="${FLEET_UNITS:-/etc/systemd/system}"
URL="${FLEET_URL:-https://127.0.0.1:7700}"
FORMER=talixio-agent   # its service before 0.72.0, also the name of Talixio Backup's agent
ACCOUNT=talixio-agent
EXE="$APP/talixio-agent"
STATE="$HOME_DIR/.talixio"
PREV="$SETUP/previous"      # what the master had before the update: holds its keys and secrets, root only
NEW="${FLEET_PAYLOAD:-/usr/lib/talixio-fleet}"   # what the package brings: the executable and these scripts
RUNNING="$SETUP/update-running"
BUSY="$SETUP/update-busy"         # left when something at work is what stopped it, for fleet-auto.sh
REFUSED="$SETUP/update-refused"   # the version the person went back from: fleet-auto.sh does not install it again by itself
LOG="$SETUP/update.log"
export FLEET_SETUP="$SETUP" FLEET_STATE="$STATE" FLEET_URL="$URL" FLEET_EXE="$EXE"

say() { printf '\n== %s\n' "$*"; }
die() { printf 'STOP: %s\n' "$*" >&2; exit 1; }
newer_or_same() { [ "$(printf '%s\n%s\n' "$2" "$1" | sort -V | sed -n 1p)" = "$2" ]; }   # $1 >= $2
version_of() { "$1" --version 2>/dev/null | awk '{ print $2 }' || true; }
as_account() { if id "$ACCOUNT" >/dev/null 2>&1; then runuser -u "$ACCOUNT" -- "$@"; else "$@"; fi; }
# for a read: the clock is root's, since that account can freeze its own programs
briefly() { if id "$ACCOUNT" >/dev/null 2>&1; then timeout -k 5 10 runuser -u "$ACCOUNT" -- "$@"; else timeout -k 5 10 "$@"; fi; }
# The master's service here: named talixio-fleet since 0.72.0, talixio-agent before.
# A unit of the former name that another program wrote is not ours.
former_is_ours() { grep -qs '" root --config "' "$UNITS/$FORMER.service"; }
service() {
    if [ ! -e "$UNITS/talixio-fleet.service" ] && former_is_ours; then echo "$FORMER"; else echo talixio-fleet; fi
}
# Both names when an update or an older package left the two: none goes on writing in the state that is copied or put back.
stop_service() {
    if [ "$(service)" != "$FORMER" ] && former_is_ours; then
        systemctl daemon-reload || true   # the new name may be written and not yet known
        systemctl stop "$FORMER" || return 1
    fi
    systemctl stop "$(service)"
}
healthy() {
    local _
    for _ in $(seq "${FLEET_WAIT:-30}"); do
        curl -fsk --max-time 5 "$URL/api/health" >/dev/null 2>&1 && return 0
        sleep 2
    done
    return 1
}
problems() { sed -n 's/^FAIL //p' "$1" | sed 's/[0-9][0-9.]*/N/g' | sort -u; }   # versions and figures left out

# api <what>: "running" prints the missions at work, "working" the agents an update would cut, "fine" the names of the secrets in order
# The token is read by the master's account: a link in its folder would otherwise have root read any file for it.
api() {
    local token
    token="$(briefly cat "$STATE/api-token")" || return 1   # a pipe left in its place would be read for ever
    FLEET_TOKEN="$token" python3 -I - "$URL" "$1" <<'PY'
import json, os, ssl, sys, urllib.request
url, what = sys.argv[1:3]
ctx = ssl.create_default_context()
ctx.check_hostname, ctx.verify_mode = False, ssl.CERT_NONE   # the master's own certificate, on this machine's loopback
path = {"running": "/api/missions", "working": "/api/update", "fine": "/api/secrets"}[what]
plain = lambda text: "  - " + "".join(c if c.isprintable() else " " for c in str(text))[:120]
req = urllib.request.Request(url + path, headers={"Authorization": "Bearer " + os.environ["FLEET_TOKEN"].strip()})
with urllib.request.urlopen(req, context=ctx, timeout=20) as r:
    got = json.load(r)
if what == "running":
    for m in got.get("missions", []):
        if m.get("state") == "running":
            print(plain(m.get("objective", "")))
elif what == "working":
    for name in got["at_work"]:
        print(plain(name))
else:
    for s in got.get("secrets", []):
        if not s.get("stale"):
            print(s["name"])
PY
}

# The new sessions' image, by the pack's own command, under the master's account and with what the master would give it.
# The key goes through the environment, never on a command line.
build_image() {
    python3 -I - "$SETUP" "$APP/packs/code/code-image" "$EXE" "$ACCOUNT" <<'PY'
import base64, os, pwd, shutil, subprocess, sys
setup, program, exe, account = sys.argv[1:5]
env = {"PATH": "/usr/local/bin:/usr/bin:/bin", "TALIXIO_AGENT": exe}
for line in open(f"{setup}/fleet.env", encoding="utf-8"):
    k, eq, v = line.strip().partition("=")
    if eq and k.strip() in ("CODE_SSH_HOST", "CODE_SSH_HOSTKEY"):
        env[k.strip()] = v.strip()
env["CODE_SSH_KEY"] = base64.b64encode(open(f"{setup}/fleet-code", "rb").read()).decode()
try:
    pwd.getpwnam(account)
    # by its full path: it is in /usr/sbin, which the command's own PATH leaves out
    who = [shutil.which("runuser", path="/usr/sbin:/sbin:/usr/bin:/bin"), "-u", account, "--"]
except KeyError:
    who = []
sys.exit(subprocess.run(who + [program], env=env, cwd="/tmp", stdin=subprocess.DEVNULL, timeout=1700).returncode)
PY
}

# --- the copy kept for going back

save() {
    local need free
    need="$(du -skc "$EXE" "$APP/packs" "$CONFIG" "$STATE" | awk 'END { print $1 }')"
    free="$(df -Pk "$SETUP" | awk 'NR == 2 { print $4 }')"
    [ "$free" -gt $((need * 2 + 200000)) ] || die "not enough disk space to keep a copy ($((need / 1024)) MB to copy, $((free / 1024)) MB free)"
    rm -rf "$PREV.new"
    install -d -m 700 "$PREV.new"
    cp -a "$EXE" "$PREV.new/talixio-agent"
    cp -a "$APP/packs" "$PREV.new/packs"
    cp -a "$CONFIG" "$PREV.new/talixio.toml"
    if [ -f "$UNITS/$(service).service" ]; then cp -a "$UNITS/$(service).service" "$PREV.new/unit"; fi
    # an archive: it keeps a link as a link, and is given back by the master's account, never by root in its folder
    tar -C "$HOME_DIR" -cf "$PREV.new/state.tar" .talixio
    version_of "$EXE" > "$PREV.new/version"
    rm -rf "$PREV"
    mv "$PREV.new" "$PREV"
}

# systemd refuses a sixth start within ten seconds, and a version put back at that moment would stay down
start_service() {
    systemctl reset-failed "$(service)" 2>/dev/null || true
    systemctl start "$(service)"
}

# Its definition as it was. The name stays the new one once the new version has taken it: going back to it would hide again the
# service of another program, and these scripts know both.
restore_unit() {
    [ -f "$PREV/unit" ] || return 0
    if [ -e "$UNITS/talixio-fleet.service" ] && former_is_ours; then   # stopped between the two: never two masters
        systemctl disable --now "$FORMER" || true
        rm -f "$UNITS/$FORMER.service"
        # what the person set beside it (systemctl edit) follows, and is not left to another program's service
        if [ -d "$UNITS/$FORMER.service.d" ] && [ ! -e "$UNITS/talixio-fleet.service.d" ]; then
            mv "$UNITS/$FORMER.service.d" "$UNITS/talixio-fleet.service.d"
        fi
    fi
    cp -a "$PREV/unit" "$UNITS/$(service).service" || return 1
    systemctl daemon-reload || true
    systemctl enable "$(service)" || return 1
}

put_back() {   # put_back <saved> <place>
    rm -rf "$2.back" "$2.failed"
    cp -a "$1" "$2.back" || return 1
    if [ -e "$2" ]; then mv "$2" "$2.failed" || return 1; fi
    mv "$2.back" "$2" || return 1
    rm -rf "$2.failed"
}

restore() {
    [ -s "$PREV/version" ] && [ -s "$PREV/state.tar" ] && [ -x "$PREV/talixio-agent" ] && [ -d "$PREV/packs" ] || { echo "no complete copy in $PREV" >&2; return 1; }
    stop_service || true
    put_back "$PREV/talixio-agent" "$EXE" && put_back "$PREV/packs" "$APP/packs" && put_back "$PREV/talixio.toml" "$CONFIG" || return 1
    restore_unit || return 1
    # shellcheck disable=SC2016
    as_account sh -c 'cd "$1" && rm -rf .talixio.back && mkdir -m 700 .talixio.back && tar -C .talixio.back -xf - \
        && rm -rf .talixio.failed && { [ ! -e .talixio ] || mv .talixio .talixio.failed; } \
        && mv .talixio.back/.talixio .talixio && rm -rf .talixio.back .talixio.failed' sh "$HOME_DIR" < "$PREV/state.tar" || return 1
    systemctl daemon-reload || true
    start_service || return 1
}

go_back() {   # go_back [blind]: blind when the master did not answer before the update either
    say "Putting version $(cat "$PREV/version") back"
    if restore && { healthy || [ "${1:-}" = blind ]; }; then
        rm -f "$RUNNING"
        echo "ok: version $(version_of "$EXE") is back"
        return 0
    fi
    cat >&2 <<TXT
STOP: the version before could not be put back entirely. The copy is intact in $PREV.
  Try again:  sudo fleet-update --rollback --yes      Look:  journalctl -u $(service) -n 50
TXT
    return 1
}

# --- installing what the package brought, away from the terminal

steps() {
    local want="$1" blind="$2" before="$SETUP/check-before" after="$SETUP/check-after" new_problems
    say "1. The new version is in place of the old one"
    FLEET_BIN="$NEW/talixio-agent" bash "$NEW/fleet-master.sh"
    [ "$(version_of "$EXE")" = "$want" ] || die "the installed version is $(version_of "$EXE"), not $want"
    healthy || die "the master does not answer"
    if [ "$blind" = blind ]; then
        echo "the master did not answer before the update, so nothing to compare: sudo fleet-secrets, then sudo fleet-check"
        return 0
    fi

    say "2. Secrets"
    if [ -r "$SETUP/fleet.env" ]; then bash "$NEW/fleet-secrets.sh" --after-update "$SETUP/update-secrets"
    else echo "no $SETUP/fleet.env: look at the Secrets page"; fi

    say "3. Checks"
    bash "$NEW/fleet-check.sh" > "$after" 2>&1 || true
    if grep -q "^FAIL the sessions' image" "$after"; then
        echo "the sessions' image has a new version: building it (a few minutes)"
        build_image
        bash "$NEW/fleet-check.sh" > "$after" 2>&1 || true
    fi
    new_problems="$(comm -13 <(problems "$before") <(problems "$after"))"
    if [ -n "$new_problems" ]; then   # a network that hiccuped is not a failed update: looked at twice
        sleep "${FLEET_RETRY:-20}"
        bash "$NEW/fleet-check.sh" > "$after" 2>&1 || true
        new_problems="$(comm -13 <(problems "$before") <(problems "$after"))"
    fi
    cat "$after"
    grep -q '^ok ' "$after" || die "fleet-check.sh did not run"
    [ -z "$new_problems" ] || die "this was fine before the update:
$new_problems"
}

first_time() {
    FLEET_BIN="$NEW/talixio-agent" bash "$NEW/fleet-master.sh"
    [ -e "$SETUP/fleet.env" ] || install -m 600 "$NEW/fleet.env.example" "$SETUP/fleet.env"
    cat <<TXT

INSTALLED: $(version_of "$EXE"). Next:
  1. The assistant (Settings → Connected accounts → My agent team): address https://<this machine>:7700, then
       sudo cat $SETUP/assistant-token        sudo cat $STATE/tls-fingerprint
  2. The code sessions' machine, as root there: fleet-sessions-host.sh '$(cat "$SETUP/fleet-code.pub" 2>/dev/null)'
  3. Here: fill $SETUP/fleet.env, then  sudo fleet-secrets && sudo fleet-check
  The web interface asks for: sudo cat $STATE/api-token
TXT
}

refuse_if_busy() {   # missions a restart would cut
    local busy
    [ -z "${FLEET_FORCE:-}" ] || return 0
    busy="$(api running)" || die "the missions could not be read: nothing was changed"
    [ -z "$busy" ] || { printf 'missions are running:\n%s\n' "$busy"; touch "$BUSY" 2>/dev/null || true; die "nothing was changed. Do it again when they are over (or sudo fleet-update --force: they would be cut)"; }
}

refuse_if_working() {   # also what is not a mission: a conversation, a scheduled task, an agent that waits for an answer
    local busy
    busy="$(api working)" || die "the agents could not be read: nothing was changed"
    [ -z "$busy" ] || { printf 'agents are at work:\n%s\n' "$busy"; touch "$BUSY" 2>/dev/null || true; die "nothing was changed: agents are at work"; }
}

apply() {
    local want="$1" was rc blind=""
    trap '' HUP INT          # a dropped connection does not stop an update half way
    umask 022                # what is installed is read by the master's account; $SETUP itself is root's alone
    if [ ! -x "$EXE" ]; then say "A new master"; first_time; exit 0; fi
    was="$(version_of "$EXE")"
    say "0. Version $was: what works now, then a copy of it"
    if healthy; then
        api fine > "$SETUP/update-secrets"
        bash "$NEW/fleet-check.sh" > "$SETUP/check-before" 2>&1 || true
        refuse_if_busy   # asked last, right before the service stops
        if [ "${FLEET_UNATTENDED:-}" = auto ]; then
            refuse_if_working
            ! { briefly test -e "$STATE/update-hold" || briefly test -L "$STATE/update-hold"; } || die "stopped from the assistant: nothing was changed"
        fi
    elif [ -n "${FLEET_UNATTENDED:-}" ]; then
        die "the master stopped answering: nothing was changed"
    else
        blind=blind
        echo "the master does not answer now: installed all the same, without comparing"
    fi

    touch "$SETUP/update-begun"   # for fleet-auto.sh: from here a failure is the version's
    stop_service
    # from here the service is stopped: whatever happens, it starts again
    set +e
    ( set -e; save )
    rc=$?
    set -e
    if [ $rc -ne 0 ]; then
        start_service || true
        die "the copy was not made: the update did not start, version $was is unchanged"
    fi
    echo "$was" > "$RUNNING"
    echo "ok: $PREV"

    set +e
    ( set -e; steps "$want" "$blind" )
    rc=$?
    set -e
    if [ $rc -ne 0 ]; then
        say "The update to $want failed"
        journalctl -u "$(service)" -n 25 --no-pager 2>/dev/null | cut -c1-300 || true
        go_back "$blind" || exit 3
        printf '\nNOT UPDATED: the master is on version %s, as before. What went wrong is above, and in %s\n' "$was" "$LOG"
        echo "Once it is solved: sudo dpkg --configure -a (or install a newer version)"
        exit 1
    fi
    rm -f "$RUNNING"
    printf '\nUPDATED: %s → %s. ' "$was" "$want"
    if [ -n "$blind" ]; then echo "Not checked: see above."
    elif grep -q '^FAIL ' "$SETUP/check-after"; then echo "What the checks report was already so before the update."
    else echo "All good."; fi
    [ -n "$blind" ] || grep '^note ' "$SETUP/check-after" || true
    echo "To go back: sudo fleet-update --rollback"
}

lock() {
    exec 9> "$SETUP/update.lock"
    flock -n 9 || die "an update is already running: sudo tail -f $LOG"
}

follow() {   # follow <pid>: shows the log until that process ends, its last lines included (tail --pid can stop before them)
    local alive=1 shown=0 size
    while [ "$alive" = 1 ]; do
        kill -0 "$1" 2>/dev/null || alive=0   # asked before reading: what it wrote last is then in the file
        size="$(stat -c %s "$LOG")"
        if [ "$size" -gt "$shown" ]; then
            head -c "$size" "$LOG" | tail -c "+$((shown + 1))" || true
        fi
        shown="$size"
        [ "$alive" = 0 ] || sleep 0.5
    done
}

from_package() {   # called by the package's postinst
    local want have rc=0 pid
    want="$(version_of "$NEW/talixio-agent")"
    [ -n "$want" ] || die "$NEW/talixio-agent does not run on this machine"
    lock
    if [ -x "$EXE" ]; then
        have="$(version_of "$EXE")"
        [ ! -e "$RUNNING" ] || die "an update was cut half way (a restart of the machine?). Put version $(cat "$RUNNING") back first: sudo fleet-update --rollback --yes"
        if [ "$have" = "$want" ]; then echo "ok: the master is already on version $want"; return 0; fi
        newer_or_same "$want" "$have" || die "the master is on $have, newer than this package ($want). To go back: sudo fleet-update --rollback"
    fi
    # in a session of its own, writing to a file: closing the terminal or Ctrl-C leaves it to finish
    ( umask 077; : > "$LOG" )
    setsid bash "$NEW/fleet-update.sh" --apply "$want" < /dev/null >> "$LOG" 2>&1 &
    pid=$!
    follow "$pid"
    wait "$pid" || rc=$?
    return "$rc"
}

# --- the package of the latest release, read through GitHub's API

# release latest | release offered <version> | release get <version> <file> <folder>. « offered » leaves with 4 when that version was
# withdrawn: no release any more, turned into a draft or a pre-release, or without its checksums. The token, if any, goes to api.github.com only: the storage the API redirects to is
# asked without it.
release() {
    python3 -I - "$REPO" "$@" <<'PY'
import json, os, sys, urllib.error, urllib.request
repo, what, *rest = sys.argv[1:]
api = os.environ.get("FLEET_GITHUB_API", "https://api.github.com") + f"/repos/{repo}/"   # another address: the tests only
token = os.environ.get("TALIXIO_GITHUB_TOKEN", "")

class Stay(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *a):
        return None

def ask(url, accept):
    if not url.startswith(api):
        sys.exit("unexpected address from GitHub")
    headers = {"Accept": accept, "User-Agent": "fleet-update"}
    if token:
        headers["Authorization"] = "Bearer " + token
    try:
        return urllib.request.build_opener(Stay).open(urllib.request.Request(url, headers=headers), timeout=60)
    except urllib.error.HTTPError as e:
        if e.code in (301, 302, 303, 307, 308) and e.headers.get("Location", "").startswith("https://"):
            return urllib.request.urlopen(urllib.request.Request(e.headers["Location"], headers={"User-Agent": "fleet-update"}), timeout=60)
        if e.code == 404 and what == "offered":
            sys.exit(4)
        sys.exit(f"GitHub answered {e.code}")
    except OSError as e:
        sys.exit(f"GitHub cannot be reached: {e}")

if what == "latest":
    print(json.load(ask(api + "releases/latest", "application/vnd.github+json"))["tag_name"].lstrip("v"))
elif what == "offered":
    got = json.load(ask(f"{api}releases/tags/v{rest[0]}", "application/vnd.github+json"))
    if got.get("draft") or got.get("prerelease") or not any(a["name"] == "SHA256SUMS" for a in got["assets"]):
        sys.exit(4)
else:
    version, name, folder = rest
    assets = json.load(ask(f"{api}releases/tags/v{version}", "application/vnd.github+json"))["assets"]
    url = next((a["url"] for a in assets if a["name"] == name), None) or sys.exit(f"release {version} has no {name}")
    with ask(url, "application/octet-stream") as r, open(f"{folder}/{name}", "wb") as f:
        while chunk := r.read(1 << 20):
            f.write(chunk)
PY
}

package_name() { echo "talixio-fleet_$1_$(dpkg --print-architecture).deb"; }
published_sum() {   # published_sum <folder of SHA256SUMS> <version>: one line for that name, or nothing at all
    local line
    line="$(awk -v n="$(package_name "$2")" '$2 == n' "$1/SHA256SUMS")"
    [[ "$line" =~ ^([0-9a-f]{64})[[:space:]] ]] && [[ "$line" != *$'\n'* ]] || return 1
    echo "${BASH_REMATCH[1]}"
}

main() {
    local mode=update yes=0 only="" want have="" deb dir sum age
    case "${1:-}" in   # called by the package, or by the lines above: never by hand
        --apply) apply "$2"; exit 0 ;;
        --ready) if [ -x "$EXE" ] && FLEET_WAIT=1 healthy; then refuse_if_busy; [ "${FLEET_UNATTENDED:-}" != auto ] || refuse_if_working; fi; exit 0 ;;
    esac
    while [ $# -gt 0 ]; do
        case "$1" in
            --check) mode=check ;;
            --latest) mode=latest ;;   # the published version alone, for fleet-auto.sh
            --sum) mode=sum ;;         # with --to: the published checksum of that version's package, for fleet-auto.sh; leaves with 4 when it was withdrawn
            --to) only="${2:-}"; [ -n "$only" ] || die "--to: which version?"; shift ;;
            --sha256)
                [[ "${2:-}" =~ ^[0-9a-f]{64}$ ]] || die "--sha256: 64 hexadecimal digits, in lower case"
                FLEET_ANNOUNCED_SUM="$2"; shift ;;
            --when-idle) export FLEET_UNATTENDED=auto ;;
            --rollback) mode=rollback ;;
            --from-package) mode=package ;;
            --force) export FLEET_FORCE=1 ;;
            --yes) yes=1 ;;
            -h|--help) echo "sudo fleet-update [--check | --rollback [--yes] | --force | --to <version> [--sha256 <sum>] [--when-idle]]"; exit 0 ;;
            *) echo "unknown option: $1" >&2; exit 2 ;;
        esac
        shift
    done
    [ "$(id -u)" = 0 ] || die "run as root (sudo fleet-update)"
    [[ "$REPO" =~ ^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$ ]] && [[ "$REPO" != *..* ]] || die "TALIXIO_REPO: owner/name"
    install -d -m 700 "$SETUP"

    if [ "$mode" = package ]; then
        from_package || exit $?
        exit 0
    fi
    [ ! -x "$EXE" ] || have="$(version_of "$EXE")"
    if [ "$mode" = rollback ]; then
        lock
        [ -s "$PREV/version" ] || die "no version to go back to ($PREV)"
        age=$(( ($(date +%s) - $(stat -c %Y "$PREV/version")) / 3600 ))
        echo "back from ${have:-nothing} to $(cat "$PREV/version"), as the master was $age hour(s) ago: what it did since (missions, conversations, secrets, settings) is lost"
        [ "$age" -lt 24 ] || [ "$yes" = 1 ] || die "that copy is more than a day old: add --yes if this is what you want"
        trap '' HUP INT
        [ -z "$have" ] || echo "$have" > "$REFUSED"
        go_back || exit 3
        echo "The package keeps its own version number; the next one published will be offered. To install it again: sudo dpkg-reconfigure talixio-fleet"
        exit 0
    fi

    # a file is the one of a version, never of « the latest »
    [ -z "${FLEET_ANNOUNCED_SUM:-}" ] || [ -n "$only" ] || die "--sha256 goes with --to"
    want="${only:-$(release latest)}" || die "the latest release of $REPO cannot be read"
    [[ "$want" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || die "unreadable version: ${want:-none}"
    if [ "$mode" = latest ]; then echo "$want"; exit 0; fi
    if [ "$mode" = sum ]; then
        dir="$(mktemp -d /var/tmp/talixio-fleet.XXXXXXXX)"
        # shellcheck disable=SC2064
        trap "rm -rf '$dir'" EXIT
        release offered "$want" || { [ $? != 4 ] || { echo "release $want was withdrawn" >&2; exit 4; }; die "release $want could not be read"; }
        release get "$want" SHA256SUMS "$dir" || die "the checksums of $want were not downloaded"
        published_sum "$dir" "$want" || die "release $want has no checksum for this machine's package"
        exit 0
    fi
    if [ -n "$only" ] && [ -n "$have" ] && [ "$have" != "$want" ] && newer_or_same "$have" "$want"; then
        die "version $have is installed, newer than $want: nothing was changed. To go back to $(cat "$PREV/version" 2>/dev/null || echo "the version before"): sudo fleet-update --rollback"
    fi
    if [ -n "$have" ] && newer_or_same "$have" "$want"; then
        echo "ok: version $have is installed, $([ -n "$only" ] && echo "the one asked for" || echo "the latest published is $want"): nothing to do"
        exit 0
    fi
    echo "installed: ${have:-none}, $([ -n "$only" ] && echo "asked for" || echo published): $want"
    if [ "$mode" = check ]; then echo "to install it: sudo fleet-update${only:+ --to $only}"; exit 0; fi

    command -v apt-get >/dev/null || die "Debian or Ubuntu only"
    deb="$(package_name "$want")"
    dir="$(mktemp -d /var/tmp/talixio-fleet.XXXXXXXX)"
    # shellcheck disable=SC2064
    trap "rm -rf '$dir'" EXIT
    release get "$want" "$deb" "$dir" && release get "$want" SHA256SUMS "$dir" || die "the package was not downloaded: nothing was changed"
    sum="$(sha256sum "$dir/$deb" | cut -d' ' -f1)"
    [ -n "$sum" ] && [ "$sum" = "$(published_sum "$dir" "$want")" ] || die "unexpected checksum for $deb: nothing was changed"
    if [ -n "${FLEET_ANNOUNCED_SUM:-}" ] && [ "$sum" != "$FLEET_ANNOUNCED_SUM" ]; then
        die "the package of $want is not the one that was announced: nothing was changed"
    fi
    chmod 755 "$dir"
    chmod 644 "$dir/$deb"
    unset TALIXIO_GITHUB_TOKEN
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq < /dev/null || true
    rm -f "$BUSY"
    # another apt at work (unattended-upgrades) is waited for
    # --reinstall: after going back, dpkg still holds the version that is wanted again
    apt-get -o DPkg::Lock::Timeout=300 install -y --reinstall "$dir/$deb" < /dev/null && return 0
    [ ! -e "$BUSY" ] || exit 75   # EX_TEMPFAIL
    die "apt did not finish: what happened is above"
}

main "$@"
