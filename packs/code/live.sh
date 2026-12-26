# A live session: Claude Code opened with Remote Control, so that the person follows it and talks to it from the
# Claude app. Sourced by session.sh, which prepares the project before and pushes the branch after, as for any session.
# Claude Code is signed in to the person's own plan: they did it once, by hand, on this machine
# (scripts/setup/fleet-live-login.sh), in a volume every live session shares, mounted at the parent of $SIGN_IN: Claude Code
# puts the lock under which it renews the sign-in beside that folder, where the other sessions see it. What this session
# remembers is in $LIVE_CONFIG, its own. No token of the master is used.
LIVE_CONFIG="$AGENT_HOME/.claude"
SIGN_IN="$AGENT_HOME/.signin/claude"
signed=(CLAUDE_CONFIG_DIR="$LIVE_CONFIG" CLAUDE_SECURESTORAGE_CONFIG_DIR="$SIGN_IN")
LIVE_STEP="${TALIXIO_CODE_LIVE_STEP:-5}"   # seconds between two looks at whether the session is idle
LIVE_START="${TALIXIO_CODE_LIVE_START:-300}"   # seconds Claude Code has to take up the task: past them, a question holds its screen
PASTE="${TALIXIO_CODE_LIVE_PASTE:-1}"      # seconds Claude Code has to take in a pasted text before Enter
LIVE_SILENCE="${TALIXIO_CODE_LIVE_SILENCE:-300}"   # seconds a changed sign-in is waited for when Claude's server does not say whose it is
TALKS_DAYS=365   # how long a companion's conversations are kept
MANAGED="${TALIXIO_CODE_MANAGED:-/etc/claude-code/managed-settings.json}"
live_ended=""
sign_in_seen=""; doubt=""; silent=""; ask_again=0   # see live_owned
OTHER_ACCOUNT="the Claude sign-in on the sessions machine is not the owner's any more, or cannot be read: a session may have replaced it. Run fleet-live-login.sh there, with --forget first"
asked_at=""; stopped_at=""; waiter=""; typed=""; busy=1; beat=0; live_stop=""
UUID='^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$'

# keep_talks: the image has Claude Code drop conversations after a day; a companion's are its memory
keep_talks() { sed -i "s/\"cleanupPeriodDays\": *[0-9]*/\"cleanupPeriodDays\": $TALKS_DAYS/" "$MANAGED"; }

# live_ready: sets $why when the session cannot start, and $sign_in_seen: the sign-in found to be the person's.
live_ready() {
    why=""
    [ -d "$SIGN_IN" ] || { why="no sign-in is mounted"; return; }
    # what any session may have left there is read within a time: a pipe instead of a file would never end
    as_agent timeout --kill-after=1 20 node "$LIB/live-login.js" "$LIVE_CONFIG" "$W" "$SIGN_IN" ${companion:+keep} 2>/dev/null \
        || { why="the session's settings could not be prepared"; return; }
    as_agent "${signed[@]}" timeout --kill-after=1 30 claude auth status 2>/dev/null | grep -q '"authMethod": *"claude.ai"' \
        || { why="Claude Code is not signed in, or its sign-in has ended: on the sessions machine, run fleet-live-login.sh"; return; }
    as_agent TALIXIO_CODE_LIB="$LIB" TALIXIO_CODE_CLAUDE_API="${TALIXIO_CODE_CLAUDE_API:-}" sh "$LIB/account.sh" "$SIGN_IN" >/dev/null 2>&1 \
        || { why="Claude's server did not say whose the sign-in is: try again, and if it lasts, run fleet-live-login.sh on the sessions machine"; return; }
    local now
    now="$(sign_in_now)"
    [ "$(whose "$now")" = "$account" ] && [ -n "$account" ] && sign_in_seen="$now" || why="$OTHER_ACCOUNT"
}

# sign_in_now: the shared sign-in as it stands, on one line; nothing when it is not one that can be read
sign_in_now() { as_agent sh "$LIB/account.sh" "$SIGN_IN" read 2>/dev/null | base64 -w 0; }
# whose <sign-in>: the account Claude's server gives it (account.js, and its exit codes)
whose() { base64 -d <<< "$1" | node "$LIB/account.js" 2>/dev/null; }

# live_owned: false once the shared sign-in is not known to be the person's: another session may have changed it while this
# one runs, and Claude Code would take it up. Asked again each time it changes, which its renewals do, and only then: the
# one already found good stays so when its access ends. What cannot be read, or is refused, gets a second look, as
# a renewal may be under way; a server that does not answer gets a few minutes.
live_owned() {
    local now owner code
    now="$(sign_in_now)"
    if [ "$now" = "$sign_in_seen" ]; then doubt=""; silent=""; return 0; fi
    [ "$SECONDS" -ge "$ask_again" ] || return 0
    owner="$(whose "$now")"; code=$?
    case "$code" in
        0) [ "$owner" = "$account" ] || return 1
           sign_in_seen="$now"; doubt=""; silent="" ;;
        2) [ -z "$doubt" ] || return 1
           doubt=1 ;;
        *) silent="${silent:-$SECONDS}"; ask_again=$((SECONDS + BOARD_BEAT))
           [ $((SECONDS - silent)) -lt "$LIVE_SILENCE" ] || return 1 ;;
    esac
}

# True once Claude has answered and nobody has written to it for $1 minutes (0: never). The notes are the agent's: read as it.
live_idle() {
    [ "$1" -gt 0 ] || return 1
    as_agent sh -c 'cd "$HOME/live" && [ -f stop.json ] && [ ! asked -nt stop.json ] && [ $(($(date +%s) - $(stat -c %Y stop.json))) -ge "$1" ]' _ "$(($1 * ${TALIXIO_CODE_LIVE_MINUTE:-60}))" 2>/dev/null
}

# True once Claude Code has taken up the task.
live_started() { as_agent sh -c '[ -f "$HOME/live/asked" ]'; }
# True once Claude Code is there, its first screens behind it (the hook SessionStart).
live_there() { as_agent sh -c '[ -f "$HOME/live/there" ]'; }

# live_push: pushes what Claude Code committed, while it stays open. The bundle is made and read as the agent: root's
# copy of it is data, whatever the agent does to the file meanwhile. What is not committed waits.
live_push() {
    local head
    head="$(as_agent_bounded git -C "$W" rev-parse HEAD 2>/dev/null)"
    news=""
    [ "$head" != "$live_head" ] || return 0
    commits=""; pushed="no commit: nothing to push"
    as_agent_bounded sh -c 'rm -rf "$1" && git -C "$2" bundle create --quiet "$1" HEAD "^$3"' _ "$O/live.bundle" "$W" "$base" >/dev/null 2>&1 || return 0
    ( umask 077; as_agent_bounded head -c "$((BUNDLE_MAX + 1))" "$O/live.bundle" > "$S/session.bundle" 2>/dev/null )
    [ "$(stat -c %s "$S/session.bundle")" -le "$BUNDLE_MAX" ] || { rm -f "$S/session.bundle"; pushed="not pushed: too large"; news="$pushed"; return 0; }
    bring_work
    [[ "$pushed" != "pushed to "* ]] || live_head="$head"
    news="$pushed"
    say "$(head -n 1 <<< "$pushed" | cut -c1-300)"
}

stop_waiting() { [ -z "$waiter" ] || { kill "$waiter" 2>/dev/null; wait "$waiter" 2>/dev/null; }; waiter=""; }

# note_talk: names the companion's conversation in the sign-in volume, for the session that takes it up
note_talk() {
    as_agent sh -c 'head -c 2000000 "$HOME/live/stop.json"' 2>/dev/null | node -e 'let s = ""; process.stdin.on("data", (d) => { s += d; }).on("end", () => { try { console.log(JSON.parse(s).session_id || ""); } catch { /* not named */ } })' > "$S/live-talk"
    [[ "$(cat "$S/live-talk")" =~ $UUID ]] && as_agent sh -c 'cat > "$1.tmp" && mv "$1.tmp" "$1"' _ "$LIVE_CONFIG/.companion" < "$S/live-talk"
}

# talk_to_take_up: prints the companion's last conversation, when the volume still holds it
talk_to_take_up() {
    local id
    id="$(as_agent head -c 100 "$LIVE_CONFIG/.companion" 2>/dev/null)"
    [[ "$id" =~ $UUID ]] && as_agent sh -c 'ls "$1"/projects/*/"$2.jsonl"' _ "$LIVE_CONFIG" "$id" >/dev/null 2>&1 && echo "$id"
}

# live_answered: Claude Code ended a turn: its commits are pushed, the board shows its answer and may bring a reply
live_answered() {
    busy=""; status=0; outcome="the session stays open"
    live_push
    if [[ "$news" = "pushed to "* ]]; then checks_follow
    elif [ -z "$news" ] && [ -n "$openpr" ] && git_root -C "$R" rev-parse --verify --quiet "refs/heads/$branch" >/dev/null && pr_text; then   # nothing to push, other words for the pull request
        local pr
        pull_request; news="$pr"
    fi
    # for Claude Code, which reaches no forge: whether its work left, and where its pull request is
    [ -z "$news" ] || tell_agent pushed "$news"
    merge_asked
    [ -z "$companion" ] || note_talk
    live_answer
    node "$LIB/answer.js" "$S/claude.json" "$S"
    # idle: it asked nothing, all it committed is at the forge, and nothing waits to be merged
    if [ -z "$merge_sha" ] && [ ! -s "$S/answer-question" ] && [ "$(as_agent_bounded git -C "$W" rev-parse HEAD 2>/dev/null)" = "$live_head" ]; then touch "$S/idle"; fi
    [ -n "$boardurl" ] || return 0
    live_listen
    live_told=1
}

# live_listen: tells the board the turn has ended, and waits there for what the person writes next
live_listen() {
    stop_waiting
    if say_turn; then
        "${board_js[@]}" wait "$said" 1000000000 "$S/live-reply" 8>&- 2>/dev/null &
        waiter=$!
    fi
    [[ "$said" != *" stop" ]] || live_stop=1
}

# live_again: this open session takes the place of one that was idle, in a container of the new version: it has nothing to
# do, and says so on the board without asking anything of anybody.
live_again() {
    busy=""; asked_at=0
    touch "$S/idle"
    [ -n "$boardurl" ] || return 0
    echo "Restarted in a new container, on the new version of the sessions' image. It has its conversation, and waits for you." > "$S/live-prompt"
    board event Notification "$S/live-prompt" >/dev/null
    : > "$S/answer-question"; : > "$S/answer-text"
    live_listen
}

# live_asked: a message was given to Claude Code: the board shows it, unless it came from there (it already has it) or is the brief
live_asked() {
    local first="$1" from_there="$typed"
    busy=1; beat=$SECONDS; live_told=""; typed=""
    rm -f "$S/idle"
    stop_waiting
    [ -n "$boardurl" ] && [ -z "$first" ] && [ -z "$from_there" ] || return 0
    as_agent sh -c 'head -c 200000 "$HOME/live/asked"' 2>/dev/null \
        | node -e 'let s = ""; process.stdin.on("data", (d) => { s += d; }).on("end", () => { try { process.stdout.write(String(JSON.parse(s).prompt || "")); } catch { /* shown without its text */ } })' > "$S/live-prompt"
    board event UserPromptSubmit "$S/live-prompt" >/dev/null
}

# live_type: gives Claude Code the board's reply as a person would: pasted, then Enter. No control character of it reaches
# the terminal, and its first line is ours: it can be neither a key, nor a command of Claude Code.
live_type() {
    { printf '\033[200~'; from_board "$S/live-reply" | tr -d '\000-\010\013-\037\177'; printf '\033[201~'; } >&8
    sleep "$PASTE"; printf '\r' >&8
    rm -f "$S/live-reply"; typed=$SECONDS
    say "a reply came from the agent board"
}

# live_doing: the last tool Claude Code started since it was written to, as its hook noted it; nothing before the first one
live_doing() {
    # a few seconds: a pipe put in its place must not hold back the checks around it
    GIT_SECONDS=5 as_agent_bounded sh -c 'cd "$HOME/live" && [ -f doing ] && [ doing -nt asked ] && head -c 2000000 doing' > "$S/live-doing" 2>/dev/null || true
}

# live_look: what happened since the last look, in its order. False when the board asked to stop.
live_look() {
    local asked answered first="" code
    asked="$(as_agent stat -c %.9Y "$AGENT_HOME/live/asked" 2>/dev/null)"; answered="$(as_agent stat -c %.9Y "$AGENT_HOME/live/stop.json" 2>/dev/null)"
    [ -n "$asked_at" ] || first=1
    if [ -n "$asked" ] && [ "$asked" != "$asked_at" ]; then
        asked_at="$asked"
        if [ -n "$answered" ] && [ "$answered" != "$stopped_at" ] && [[ "$answered" < "$asked" ]]; then stopped_at="$answered"; live_answered; fi
        live_asked "$first"
    fi
    if [ -n "$answered" ] && [ "$answered" != "$stopped_at" ]; then stopped_at="$answered"; live_answered; fi
    [ -n "$boardurl" ] || return 0
    [ -z "$live_stop" ] || return 1
    if [ -n "$waiter" ] && ! kill -0 "$waiter" 2>/dev/null; then
        wait "$waiter"; code=$?; waiter=""
        case "$code" in 0) live_type ;; 3) return 1 ;; esac
    fi
    if [ -n "$typed" ] && [ $((SECONDS - typed)) -ge "$LIVE_START" ]; then
        typed=""; echo "The last reply did not reach Claude Code: write it in the Claude app." > "$S/live-prompt"
        board event Notification "$S/live-prompt" >/dev/null
    fi
    if [ -n "$busy" ] && [ $((SECONDS - beat)) -ge "$BOARD_BEAT" ]; then
        beat=$SECONDS
        live_doing
        [[ "$(board event PreToolUse "$S/live-doing")" != *" stop" ]] || return 1
    fi
}

# live_run <name> <rules> <idle minutes>: runs until the person ends it (/exit), it is idle, the board asks to
# stop, or the time is over. Sets $status.
live_run() {
    local name="$1" rules="$2" idle="$3" pid started="" since=$SECONDS go_on="" task=""
    live_head="$base"; beat=$SECONDS
    commits=""; pushed="no commit: nothing to push"; news=""
    [ -z "$companion" ] || go_on="$(talk_to_take_up)"
    as_agent sh -c 'rm -rf "$HOME/live" && mkdir "$HOME/live"'
    checks_follow   # of what an earlier session of this branch pushed
    # a keyboard nobody types on, and that never closes: an end of input would end Claude Code
    mkfifo -m 600 "$S/keys"; exec 8<>"$S/keys"
    # started again while nobody wrote to it: it is told nothing, which would be a turn to pay
    [ -n "$again" ] || task="Your task:

$(cat "$S/brief.md")"
    # what Claude Code is told goes through variables the shell drops before it starts: nothing to quote
    timeout --kill-after=30 "${minutes}m" setpriv --reuid="$AGENT_UID" --regid="$AGENT_UID" --clear-groups --inh-caps=-all --bounding-set=-all \
        env -i HOME="$AGENT_HOME" "${signed[@]}" PATH="$PATH" LANG=C.UTF-8 TERM=xterm-256color SHELL=/bin/sh DISABLE_AUTOUPDATER=1 "${tools[@]}" "${proxy[@]}" \
        L_DIR="$W" L_NAME="$name" L_RULES="$rules" L_SETTINGS="$LIB/live-settings.json" L_GO_ON="$go_on" L_TASK="$task" \
        script -qefc 'stty rows 50 cols 200; cd "$L_DIR" || exit 1
            set -- --remote-control "$L_NAME" --settings "$L_SETTINGS" --permission-mode bypassPermissions --append-system-prompt "$L_RULES"
            [ -z "$L_TASK" ] || set -- "$@" "$L_TASK"
            [ -z "$L_GO_ON" ] || set -- --resume "$L_GO_ON" "$@"
            unset L_GO_ON L_DIR L_NAME L_RULES L_SETTINGS L_TASK
            exec claude "$@"' /dev/null \
        <&8 8>&- 2>&1 > >(node "$LIB/live-screen.js" "$S/brief.md" "$S/claude.err" 8>&-) &
    pid=$!
    while kill -0 "$pid" 2>/dev/null; do
        sleep "$LIVE_STEP"
        if [ "$SECONDS" -ge "$deadline" ]; then end_turn "$pid"; break; fi
        if ! live_owned; then live_ended="$OTHER_ACCOUNT"; say "$OTHER_ACCOUNT"; end_turn "$pid"; break; fi
        if ! live_look; then stopped=1; live_ended="$ASKED"; end_turn "$pid"; break; fi
        if asked_to_end; then live_ended="$ASKED"; end_turn "$pid"; break; fi
        if live_idle "$idle"; then live_ended="ended after $idle minutes without a message"; end_turn "$pid"; break; fi
        if [ -z "$started" ] && [ -n "$again" ] && live_there; then started=1; live_started || live_again; fi
        [ -n "$started" ] || ! live_started || started=1
        checks_look; merge_look
        if [ -z "$started" ] && [ $((SECONDS - since)) -ge "$LIVE_START" ]; then
            say "Claude Code did not take up the ${again:+conversation}${task:+task}: a question may hold its screen (below); fleet-live-login.sh answers it once"
            end_turn "$pid"; break
        fi
    done
    stop_waiting; checks_stop; merge_wait
    [ -z "$merge_sha" ] || merge_over "not merged: the session ended before its checks did; ask for it again"
    wait "$pid"; status=$?
    [ "$status" -eq 0 ] || [ "$SECONDS" -lt "$deadline" ] || status=124
    [ -z "$live_ended" ] || status=0
    exec 8>&-; rm -f "$S/keys"
}

# Writes what the session answered last, and what it cost, as `claude -p` would have ($S/claude.json). Its notes are
# read as the agent's account: a link to a file of root's leads nowhere.
live_answer() {
    local n
    for n in stop status; do
        as_agent sh -c 'f="$HOME/live/$1.json"; [ -f "$f" ] && head -c 2000000 "$f"' _ "$n" > "$S/live-$n.json" 2>/dev/null || true
    done
    node -e '
const fs = require("fs"), read = (f) => { try { return JSON.parse(fs.readFileSync(f, "utf8")); } catch (e) { return null; } };
const stop = read(process.argv[1]), cost = (read(process.argv[2]) || {}).cost || {};
if (stop) console.log(JSON.stringify({ is_error: false, result: String(stop.last_assistant_message || ""), total_cost_usd: cost.total_cost_usd, duration_ms: cost.total_duration_ms }));
' "$S/live-stop.json" "$S/live-status.json" > "$S/claude.json" 2>/dev/null || true
    # the last screen only helps when Claude never answered
    [ ! -s "$S/claude.json" ] || : > "$S/claude.err"
    rm -f "$S/live-stop.json" "$S/live-status.json"
}
