# A live session: Claude Code opened with Remote Control, so that the person follows it and talks to it from the
# Claude app. Sourced by session.sh, which prepares the project before and pushes the branch after, as for any session.
# Claude Code is signed in to the person's own plan: they did it once, by hand, on this machine
# (scripts/setup/fleet-live-login.sh), in a volume mounted at $LIVE_CONFIG. No token of the master is used.
LIVE_CONFIG="$AGENT_HOME/.claude"
LIVE_STEP="${TALIXIO_CODE_LIVE_STEP:-5}"   # seconds between two looks at whether the session is idle
LIVE_START="${TALIXIO_CODE_LIVE_START:-300}"   # seconds Claude Code has to take up the task: past them, a question holds its screen
live_ended=""

# Says why the session cannot start, or nothing.
live_ready() {
    [ -d "$LIVE_CONFIG" ] || { echo "no sign-in volume is mounted"; return; }
    as_agent CLAUDE_CONFIG_DIR="$LIVE_CONFIG" node "$LIB/live-login.js" "$LIVE_CONFIG" "$W" 2>/dev/null \
        || { echo "the sign-in volume could not be prepared"; return; }
    as_agent CLAUDE_CONFIG_DIR="$LIVE_CONFIG" timeout 30 claude auth status 2>/dev/null | grep -q '"authMethod": *"claude.ai"' \
        || echo "Claude Code is not signed in for this project, or its sign-in has ended: on the sessions machine, run fleet-live-login.sh $project"
}

# True once Claude has answered and nobody has written to it for $1 minutes. The notes are the agent's: read as it.
live_idle() {
    as_agent sh -c 'cd "$HOME/live" && [ -f stop.json ] && [ ! asked -nt stop.json ] && [ $(($(date +%s) - $(stat -c %Y stop.json))) -ge "$1" ]' _ "$(($1 * ${TALIXIO_CODE_LIVE_MINUTE:-60}))" 2>/dev/null
}

# True once Claude Code has taken up the task.
live_started() { as_agent sh -c '[ -f "$HOME/live/asked" ]'; }

# live_run <name> <rules> <idle minutes>: runs until the person ends it (/exit), it is idle, or the time is over. Sets $status.
live_run() {
    local name="$1" rules="$2" idle="$3" pid started="" since=$SECONDS
    as_agent sh -c 'rm -rf "$HOME/live" && mkdir "$HOME/live"'
    # a keyboard nobody types on, and that never closes: an end of input would end Claude Code
    mkfifo -m 600 "$S/keys"; exec 8<>"$S/keys"
    # what Claude Code is told goes through variables the shell drops before it starts: nothing to quote
    timeout --kill-after=30 "${minutes}m" setpriv --reuid="$AGENT_UID" --regid="$AGENT_UID" --clear-groups --inh-caps=-all --bounding-set=-all \
        env -i HOME="$AGENT_HOME" CLAUDE_CONFIG_DIR="$LIVE_CONFIG" PATH="$PATH" LANG=C.UTF-8 TERM=xterm-256color SHELL=/bin/sh DISABLE_AUTOUPDATER=1 "${tools[@]}" "${proxy[@]}" \
        L_DIR="$W" L_NAME="$name" L_RULES="$rules" L_SETTINGS="$LIB/live-settings.json" L_TASK="Your task:

$(cat "$S/brief.md")" \
        script -qefc 'stty rows 50 cols 200; cd "$L_DIR" || exit 1
            set -- --remote-control "$L_NAME" --settings "$L_SETTINGS" --permission-mode bypassPermissions --append-system-prompt "$L_RULES" "$L_TASK"
            unset L_DIR L_NAME L_RULES L_SETTINGS L_TASK
            exec claude "$@"' /dev/null \
        <&8 8>&- 2>&1 > >(node "$LIB/live-screen.js" "$S/brief.md" "$S/claude.err" 8>&-) &
    pid=$!
    while kill -0 "$pid" 2>/dev/null; do
        sleep "$LIVE_STEP"
        if [ "$SECONDS" -ge "$deadline" ]; then end_turn "$pid"; break; fi
        if live_idle "$idle"; then live_ended="ended after $idle minutes without a message"; end_turn "$pid"; break; fi
        [ -n "$started" ] || ! live_started || started=1
        if [ -z "$started" ] && [ $((SECONDS - since)) -ge "$LIVE_START" ]; then
            say "Claude Code did not take up the task: a question may hold its screen (below); fleet-live-login.sh $project answers it once"
            end_turn "$pid"; break
        fi
    done
    wait "$pid"; status=$?
    [ "$status" -eq 0 ] || [ "$SECONDS" -lt "$deadline" ] || status=124
    [ -z "$live_ended" ] || status=0
    exec 8>&-; rm -f "$S/keys"
}

# Writes what the session answered last, and what it cost, as `claude -p` would have ($S/claude.json). Once nothing of the
# agent's account runs any more; its notes are read as that account: a link to a file of root's leads nowhere.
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
