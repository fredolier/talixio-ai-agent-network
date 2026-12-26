# Runs code nobody trusts yet (a project under audit, an unknown package) for Claude Code, apart from it: as a second
# account that reaches no network at all, not even the container's own loopback, and that can neither read nor change
# what the session's account holds: the Claude sign-in, the notes, the project. Sourced by session.sh, as root in the
# container. Claude Code asks through files of its own (run-apart); root reads them as its account, as data.
# No right is added to the container for it. Shared with the session all the same: its memory, its disk, the kernel, the list of processes.
APART_UID=65531
APART="${WORK:?}/apart"                              # root's; the second account owns only what is inside, for one run
APART_SECONDS="${TALIXIO_CODE_APART_SECONDS:-600}"   # one run, at most
APART_MAX=1073741824                                 # bytes copied in; one file written there is no larger
APART_SCRIPT_MAX=262144
APART_PROCESSES=512
# where every account may write: closed to the second one, which could leave there a file the first would trust
SHARED="${TALIXIO_CODE_SHARED:-/tmp /var/tmp /dev/shm /dev/mqueue /run/lock}"
EVERYWHERE="${TALIXIO_CODE_EVERYWHERE:-/}"
RUN_ID='^[0-9a-f]{16}$'
apart_pid=""

as_apart() {
    setpriv --reuid="$APART_UID" --regid="$APART_UID" --clear-groups --inh-caps=-all --bounding-set=-all \
        env -i HOME="$APART/run" TMPDIR="$APART/run/tmp" PATH="$PATH" LANG=C.UTF-8 TERM=dumb "$@"
}

# apart_clear: ends what the last run left, and throws its files away
apart_clear() { end_account as_apart "$APART_UID"; rm -rf "${APART:?}/run"; }

# apart_ready: closes what the second account must not reach, then waits for requests. False when one wall is missing: it is
# then not offered.
apart_ready() {
    local shared wall
    # without the session's own walls there is no firewall to add to
    [ -n "$egress_pid" ] || return 1
    for wall in /usr/sbin/iptables /usr/sbin/ip6tables; do
        [ "$wall" = /usr/sbin/iptables ] || [ -e /proc/net/if_inet6 ] || continue
        "$wall" -w -I OUTPUT -m owner --uid-owner "$APART_UID" -j REJECT 2>/dev/null || return 1
    done
    for shared in $SHARED; do
        [ ! -d "$shared" ] || { chown "0:$AGENT_UID" "$shared" && chmod 1770 "$shared"; } || return 1
    done
    chmod 700 "$AGENT_HOME" "$W" "$O" && mkdir -m 711 "$APART" || return 1
    # nor may it write anywhere else: a program changed there would be run by the first one
    shared="$(as_apart find "$EVERYWHERE" \( -path /proc -o -path /sys \) -prune -o ! -type l ! -type c -writable -print -quit 2>/dev/null)"
    [ -z "$shared" ] || { say "run-apart is not offered: the second account may write $(tr -c '\40-\176' '?' <<< "$shared")"; return 1; }
    # the walls are tried, not supposed
    ! as_apart sh -c 'ls "$1" || ls "$2"' _ "$AGENT_HOME" "$W" >/dev/null 2>&1 || return 1
    as_agent mkdir -m 700 "$AGENT_HOME/apart" || return 1
    apart_loop > /dev/null 2>&1 &
    apart_pid=$!
}

apart_stop() {
    [ -n "$apart_pid" ] || return 0
    kill "$apart_pid" 2>/dev/null; wait "$apart_pid" 2>/dev/null
    apart_pid=""
    apart_clear
}

# apart_wanted <id>: run-apart still waits for it (Claude Code may have cut it)
apart_wanted() { [ -n "$(as_agent_bounded find "$AGENT_HOME/apart/$1/alive" -newermt '-15 seconds' 2>/dev/null)" ]; }

apart_loop() {
    local id
    while sleep 1; do
        id="$(as_agent_bounded sh -c 'cd "$HOME/apart" && for r in */request; do [ -f "$r" ] && echo "${r%/request}" && break; done' 2>/dev/null | head -c 100)"
        [[ "$id" =~ $RUN_ID ]] || continue
        as_agent_bounded rm -f "$AGENT_HOME/apart/$id/request"
        apart_wanted "$id" || { as_agent_bounded rm -rf "$AGENT_HOME/apart/$id"; continue; }
        apart_run "$id" > "$S/apart.answer"
        apart_clear
        # what it printed goes back without the characters that act on a terminal; under its final name last, once all is there
        tr -d '\000-\010\013-\037\177' < "$S/apart.answer" | as_agent_bounded sh -c 'cd "$HOME/apart/$1" && cat > output && mv output answer' _ "$id" 2>/dev/null
        apart_wanted "$id" || as_agent_bounded rm -rf "$AGENT_HOME/apart/$id"
    done
}

# apart_run <id>: one run. Prints its status, then what it printed.
apart_run() {
    local id="$1"
    apart_clear
    [ "$left" -eq 0 ] || { echo 125; echo "an earlier run would not stop"; return; }
    mkdir -m 700 "$APART/run" && chown "$APART_UID:$APART_UID" "$APART/run" && as_apart mkdir "$APART/run/files" "$APART/run/tmp" || { echo 125; echo "no place to run it"; return; }
    if ! as_agent_bounded head -c "$APART_MAX" "$AGENT_HOME/apart/$id/files.tar" 2>/dev/null | as_apart tar -C "$APART/run/files" -x --no-same-owner 2>/dev/null \
        || ! as_agent_bounded head -c "$APART_SCRIPT_MAX" "$AGENT_HOME/apart/$id/script" 2>/dev/null | as_apart sh -c 'cat > "$HOME/script"'; then
        echo 125; echo "the files could not be copied: $((APART_MAX / 1048576)) MB at most"; return
    fi
    as_agent_bounded rm -f "$AGENT_HOME/apart/$id/files.tar"
    # the first to go when memory runs out, before the session
    still="apart_wanted $id"
    run_bounded as_apart "$APART_SECONDS" "$S/apart" "$SHOWN" env CI=1 "${tools[@]}" bash -c 'echo 1000 > /proc/self/oom_score_adj; ulimit -c 0 -u "$1" -f "$2"; cd "$HOME/files" && exec bash -e "$HOME/script"' _ "$APART_PROCESSES" "$((APART_MAX / 1024))"
    echo "$code"
    cat "$S/apart.out"
}
