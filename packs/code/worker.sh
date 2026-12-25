# The session script when an agent of the cluster codes itself (CODE_WORKER): no Claude Code, one short job. Sourced by
# session.sh, as root in the container. The agent's files are data in $S/tree, which root copies without reading them as
# anything; git and the project's own code run on them as the account without rights, like in a session.
LISTED=300               # files shown after a take
SHOWN=20000              # bytes shown of what a try printed: its end

# lay_tree: the agent's files into $W, written by the account without rights
lay_tree() { tar -C "$S/tree" -c . | as_agent tar -C "$W" -x --no-same-owner --no-overwrite-dir; }

worker_take() {
    local links
    links="$(git_root -C "$R" ls-tree -r "$base" | sed -n 's/^1[26]0000 [a-z]* [0-9a-f]*\t//p' | head -n 20)"
    rm -rf "$W/.git"     # nothing but the files goes to the agent
    result taken "base: $base
--- files (the first $LISTED) ---
$(git_root -C "$R" ls-tree -r --name-only "$base" | head -n "$LISTED")${links:+
--- links and submodules, left out: they stay as they are in the project ---
$links}"
}

worker_try() {
    local code=0
    mkdir -p "$W" "$O"; chown "$AGENT_UID:$AGENT_UID" "$W" "$O"
    lay_tree || { result failed "the files could not be laid out"; return 1; }
    as_agent sh -c 'cat > "$1"' _ "$O/try.sh" < "$S/brief.md"
    timeout --kill-after=10 "$((minutes * 60))s" setpriv --reuid="$AGENT_UID" --regid="$AGENT_UID" --clear-groups --inh-caps=-all --bounding-set=-all \
        env -i HOME="$AGENT_HOME" PATH="$PATH" LANG=C.UTF-8 TERM=dumb CI=1 "${proxy[@]}" \
        sh -c 'cd "$1" && exec bash -e "$2"' _ "$W" "$O/try.sh" < /dev/null > "$S/try.out" 2>&1 || code=$?
    end_agent
    [ "$code" -ne 124 ] || echo "stopped after $minutes minutes" >> "$S/try.out"
    result "the script ended with status $code$([ "$code" -eq 0 ] && echo ' (success)' || echo ' (failure)')" "--- what it printed$([ "$(stat -c %s "$S/try.out")" -le "$SHOWN" ] || echo ' (the end)') ---
$(tail -c "$SHOWN" "$S/try.out")"
}

worker_send() {
    # a file made here has no way to be executable, and one that was stays so
    as_agent git -C "$W" config core.fileMode false
    # the agent's files take the place of the regular ones: what it removed goes, links and submodules stay
    ( cd "$W" && as_agent git ls-files -s -z | sed -nz 's/^100[0-7]* [0-9a-f]* 0\t//p' | as_agent xargs -0 -r rm -f -- ) && lay_tree \
        || { result failed "the files could not be laid over the project"; return 1; }
    as_agent_bounded git -C "$W" add -A >/dev/null 2>&1
    as_agent_bounded git -C "$W" commit --quiet --no-verify -F - < "$S/brief.md" >/dev/null 2>&1
    node -e 'const fs = require("fs"); fs.writeFileSync(process.argv[2], JSON.stringify({ result: fs.readFileSync(process.argv[1], "utf8") }))' "$S/brief.md" "$S/claude.json"
    collect
    [[ "$pushed" = "pushed to "* ]] || { result "$pushed"; return 1; }
    result "$pushed" "tip: $(git_root -C "$R" rev-parse "refs/heads/$branch")
--- commits ---
$commits
--- files changed ---
$(git_root -C "$R" diff --stat=120 "$base" "refs/heads/$branch" | tail -n 50)"
}
