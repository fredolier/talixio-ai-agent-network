# What root asks the forge of the project for a session, with the git token Claude Code never holds: the pull request of the
# branch, and how the checks (CI) of what it pushed go. Sourced by session.sh. Claude Code writes the title and the text of the
# pull request in ~/pull-request.md, and reads the state of the checks in ~/live/checks.
CHECKS_BEAT="${TALIXIO_CODE_CHECKS_BEAT:-60}"   # seconds between two looks at the checks of the last push
CHECKS_NONE=600; CHECKS_MAX=7200                # seconds after which they are no longer looked at: none came, or they still run
PR_TEXT_MAX=20000
# told to Claude Code
PR_RULE="The pull request's title and text are yours to write, for the person who will review it: put them in ~/pull-request.md, the title alone on the first line (120 characters at most), then what changed, why, and how it was checked. The session puts them on the draft pull request once you have answered, and again when you change that file. Everyone who can read the repository reads them: no secret, no person's or customer's name."
CHECKS_RULE="~/live/checks says how the checks (CI) of your last push go, by name and result: they run after you answered, so read it when you take the work up again, and repair what failed because of you."

# forge_env: sets forge_at, the environment of forge.js. False when the project's address is not one of a forge it knows.
forge_env() {
    local address="${TALIXIO_CODE_FORGE_ADDRESS:-$url}"
    if [ "$forge" = github ] && [[ "$address" =~ ^https://github\.com/([A-Za-z0-9_.-]+)/([A-Za-z0-9_.-]+)$ ]]; then
        forge_at=(FORGE=github OWNER="${BASH_REMATCH[1]}" REPO="${BASH_REMATCH[2]%.git}" API="${TALIXIO_CODE_GITHUB_API:-https://api.github.com}")
    elif [ "$forge" = gitlab ] && [[ "$address" =~ ^https://([a-z0-9.-]+(:[0-9]{1,5})?)/([A-Za-z0-9_.-]+(/[A-Za-z0-9_.-]+)+)$ ]]; then
        forge_at=(FORGE=gitlab PROJECT="${BASH_REMATCH[3]%.git}" API="${TALIXIO_CODE_GITLAB_API:-https://${BASH_REMATCH[1]}/api/v4}")
    else return 1; fi
    forge_at+=(BRANCH="$branch" TOKEN_FILE="$S/git-token")
}

# pr_text: what Claude Code wrote for the pull request, brought to $S/pr-text as data. True when it is new.
pr_text() {
    ( umask 077; GIT_SECONDS=5 as_agent_bounded sh -c '[ -f "$HOME/pull-request.md" ] && head -c "$1" "$HOME/pull-request.md"' _ "$PR_TEXT_MAX" > "$S/pr-new" 2>/dev/null )
    [ -s "$S/pr-new" ] && ! cmp -s "$S/pr-new" "$S/pr-text" || return 1
    mv "$S/pr-new" "$S/pr-text"
}

# pull_request (CODE_OPEN_PR): opens the branch's, or finds it and brings its words up to date. Sets $pr, one line, empty when the
# project has none.
pull_request() {
    local forge_at last="refs/heads/$branch" subject=""
    pr=""
    [ -n "$openpr" ] && forge_env || return 0
    pr_text || true
    # a companion's brief is about the session, not about the work: its last commit gives the title it did not write
    if [ -n "$companion" ]; then
        [ -z "$ci_commit" ] || [ "$(git_root -C "$R" rev-parse "$last")" != "$ci_commit" ] || last="$ci_commit^1"
        subject="$(git_root -C "$R" log -1 --format=%s "$last" 2>/dev/null)"
    fi
    pr="$(env "${forge_at[@]}" BASE="$from" DRAFT="$openpr" BRIEF="$S/brief.md" ANSWER="$S/claude.json" TEXT="$S/pr-text" SUBJECT="$subject" \
        node "$LIB/open-pr.js" 2>/dev/null | tr -c '\12\40-\176' '?' | head -n 1)"
}

# checks_follow: from now on, the checks of what the branch holds at the forge are looked at. Nothing when it holds nothing.
checks_follow() {
    checks_stop
    checks_sha="$(git_root -C "$R" rev-parse --verify --quiet "refs/heads/$branch^{commit}")" || { checks_sha=""; return 0; }
    checks_from=$SECONDS; checks_at=$SECONDS; checks_over=0; checks_said="checks of the last push (${checks_sha:0:7}): not known yet"
    tell_agent checks "$checks_said"
}
checks_stop() { [ -z "$checks_pid" ] || { kill "$checks_pid" 2>/dev/null; wait "$checks_pid" 2>/dev/null; }; checks_pid=""; checks_sha=""; }
checks_pid=""; checks_sha=""

# checks_look: one step, which never waits: asks the forge, or tells Claude Code what it answered when that changed
checks_look() {
    local forge_at code said
    [ -n "$checks_sha" ] || return 0
    if [ -z "$checks_pid" ]; then
        [ $((SECONDS - checks_at)) -ge "$CHECKS_BEAT" ] || return 0
        checks_at=$SECONDS
        forge_env || { checks_sha=""; tell_agent checks "checks of the last push: this forge is not one they can be read from"; return 0; }
        timeout 60 env "${forge_at[@]}" SHA="$checks_sha" node "$LIB/checks.js" > "$S/checks" 2>/dev/null 8>&- &
        checks_pid=$!
        return 0
    fi
    ! kill -0 "$checks_pid" 2>/dev/null || return 0
    wait "$checks_pid"; code=$?; checks_pid=""
    said="$(tr -c '\12\40-\176' '?' < "$S/checks")"
    # twice over: a workflow starts others when it ends
    if [ "$code" -eq 0 ]; then checks_over=$((checks_over + 1)); else checks_over=0; fi
    if [ "$checks_over" -ge 2 ] || [ "$code" -eq 5 ] || { [ "$code" -eq 4 ] && [ $((SECONDS - checks_from)) -ge "$CHECKS_NONE" ]; }; then checks_sha=""
    elif [ $((SECONDS - checks_from)) -ge "$CHECKS_MAX" ]; then checks_sha=""; said="$said
(no longer looked at)"; fi
    [ -z "$said" ] || [ "$said" = "$checks_said" ] || { checks_said="$said"; tell_agent checks "$said"; }
}

# tell_agent <name> <text>: a note for Claude Code in ~/live, written as its account. A few seconds: a pipe put in its place must
# not hold back the loop.
tell_agent() { printf '%s\n' "$2" | GIT_SECONDS=5 as_agent_bounded sh -c 'cat > "$HOME/live/$1"' _ "$1" 2>/dev/null || true; }
