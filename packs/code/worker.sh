# The session script when an agent of the cluster codes itself (CODE_WORKER): no Claude Code, one short job. Sourced by
# session.sh, as root in the container. The agent's files are data in $S/tree, which root copies without reading them as
# anything; git and the project's own code run on them as the account without rights, like in a session.
LISTED=300               # files shown after a take
SHOWN=20000              # bytes shown of what a try printed: its end
SHOWN_SUCCESS=4000       # the same once it succeeded: an agent sends all it was shown again at each of its calls

# lay_tree: the agent's files into $W, written by the account without rights. Dated now (--touch): with the date of the copy,
# a file changed without a change of size could look to git like the one it replaces, and would not be sent.
lay_tree() { tar -C "$S/tree" -c . | as_agent tar -C "$W" -x --touch --no-same-owner --no-overwrite-dir; }

# submodules: the path of each one at the commit the work starts from, ended by a null
submodules() { git_root -C "$R" ls-tree -r -z "$base" | sed -nz 's/^160000 [a-z]* [0-9a-f]*\t//p'; }

worker_take() {
    local links
    links="$(git_root -C "$R" ls-tree -r "$base" | sed -n 's/^1[26]0000 [a-z]* [0-9a-f]*\t//p' | head -n 20)"
    # a submodule leaves an empty folder: gone too, so that nobody works in it
    submodules | while IFS= read -r -d '' at; do rmdir "$W/$at" 2>/dev/null; done
    rm -rf "$W/.git"     # nothing but the files goes to the agent
    result taken "base: $base
--- files (the first $LISTED) ---
$(git_root -C "$R" ls-tree -r --name-only "$base" | head -n "$LISTED")${links:+
--- links and submodules, left out: they stay as they are in the project ---
$links}"
}

worker_try() {
    local code=0 limit=$((minutes * ${TALIXIO_CODE_MINUTE:-60})) shown=$SHOWN started tailer
    mkdir -p "$W" "$O"; chown "$AGENT_UID:$AGENT_UID" "$W" "$O"
    lay_tree || { result failed "the files could not be laid out"; return 1; }
    as_agent sh -c 'cat > "$1"' _ "$O/try.sh" < "$S/brief.md"
    # only the end is kept, as it comes: a script that prints without stopping fills no disk
    mkfifo -m 600 "$S/try.pipe"
    tail -c "$((SHOWN + 1))" < "$S/try.pipe" > "$S/try.out" &
    tailer=$!
    started=$SECONDS
    timeout --kill-after=10 "${limit}s" setpriv --reuid="$AGENT_UID" --regid="$AGENT_UID" --clear-groups --inh-caps=-all --bounding-set=-all \
        env -i HOME="$AGENT_HOME" PATH="$PATH" LANG=C.UTF-8 TERM=dumb CI=1 "${tools[@]}" "${proxy[@]}" \
        sh -c 'cd "$1" && exec bash -e "$2"' _ "$W" "$O/try.sh" < /dev/null > "$S/try.pipe" 2>&1 || code=$?
    # root may not signal the agent's processes: past its time, `timeout` ends itself and answers something else than 124
    [ $((SECONDS - started)) -lt "$limit" ] || code=124
    end_agent
    [ "$left" -eq 0 ] || kill "$tailer" 2>/dev/null
    wait "$tailer"
    [ "$code" -ne 124 ] || echo "stopped after $minutes minutes" >> "$S/try.out"
    [ "$code" -ne 0 ] || shown=$SHOWN_SUCCESS
    result "the script ended with status $code$([ "$code" -eq 0 ] && echo ' (success)' || echo ' (failure)')" "--- what it printed$([ "$(stat -c %s "$S/try.out")" -le "$shown" ] || echo ' (the end)') ---
$(tail -c "$shown" "$S/try.out")"
}

worker_send() {
    local at skipped
    while IFS= read -r -d '' at; do
        [ -z "$(find "$S/tree/$at" -type f 2>/dev/null | head -n 1)" ] || { result failed "$at is a submodule, another project: what is written there cannot be sent. Remove it"; return 1; }
    done < <(submodules)
    # a file made here has no way to be executable, and one that was stays so
    as_agent git -C "$W" config core.fileMode false
    # the agent's files take the place of the regular ones: what it removed goes, links and submodules stay
    ( cd "$W" && as_agent git ls-files -s -z | sed -nz 's/^100[0-7]* [0-9a-f]* 0\t//p' | as_agent xargs -0 -r rm -f -- ) && lay_tree \
        || { result failed "the files could not be laid over the project"; return 1; }
    skipped="$(as_agent_bounded git -C "$W" ls-files --others --ignored --exclude-standard --directory 2>/dev/null | head -n 20)"
    as_agent_bounded git -C "$W" add -A >/dev/null 2>&1
    as_agent_bounded git -C "$W" commit --quiet --no-verify -F - < "$S/brief.md" >/dev/null 2>&1
    node -e 'const fs = require("fs"); fs.writeFileSync(process.argv[2], JSON.stringify({ result: fs.readFileSync(process.argv[1], "utf8") }))' "$S/brief.md" "$S/claude.json"
    collect
    [[ "$pushed" = "pushed to "* ]] || { result "$pushed"; return 1; }
    result "$pushed" "tip: $(git_root -C "$R" rev-parse "refs/heads/$branch")
--- commits ---
$commits
--- files changed ---
$(git_root -C "$R" diff --stat=120 "$base" "refs/heads/$branch" | tail -n 50)${skipped:+
--- not sent: the project ignores these files (.gitignore) ---
$skipped}"
}
