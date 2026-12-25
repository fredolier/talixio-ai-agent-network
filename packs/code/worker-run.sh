# What code-take, code-try and code-send share: an agent of the cluster codes itself, in a directory of its own, and
# everything that touches the forge or runs the project's code happens in a disposable container. Sourced after lib.sh
# and project.sh, never run.
RECORD=.talixio-take     # in the agent's directory: which project, branch and commit it holds. A note, never a right:
                         # code-send checks each line again against the operator's list and the repository
MAX_TREE_KB=204800       # a tree is copied whole each time
SLOT_SECONDS=300         # how long a run waits for its turn
STALE_SECONDS=2400       # no run lives longer: what a command stopped by force left behind is removed after that

# worker_rules <project>: the operator's rules, and whether agents may code on it.
worker_rules() {
    project_rules "$1"
    [ -n "$worker" ] || die "the owner has not opened project \"$1\" to the cluster's own agents (rule worker in CODE_PROJECTS): tell your parent"
    # the command cannot know which model reads the code, nor where it runs
    [ -z "$client" ] && [ "$europe" = 0 ] || die "project \"$1\" belongs to a client or stays in Europe by its owner's rule: the cluster's agents do not code on it; tell your parent"
}

# read_record <directory>: sets $project, $branch, $base and $sent (1 once the branch was pushed).
read_record() {
    local key value
    project=""; branch=""; base=""; sent=0
    [ -d "$1" ] && [ ! -L "$1" ] || die "the first argument is the directory code-take filled"
    [ -f "$1/$RECORD" ] && [ ! -L "$1/$RECORD" ] || die "$1 does not come from code-take (no $RECORD in it): give that directory itself"
    while IFS='=' read -r key value; do
        case "$key" in project) project="$value" ;; branch) branch="$value" ;; base) base="$value" ;; sent) [ "$value" != 1 ] || sent=1 ;; esac
    done < <(head -c 1000 "$1/$RECORD")
    [[ "$project" =~ ^[a-z0-9][a-z0-9_-]{0,39}$ ]] && [[ "$branch" =~ ^fleet/[a-z0-9][a-z0-9-]{0,39}-[0-9]{8}-[0-9]{4}$ ]] && [[ "$base" =~ ^[0-9a-f]{40}([0-9a-f]{24})?$ ]] \
        || die "$RECORD was changed: take the project again with code-take, in another directory"
}

# write_record <directory>: never through a link.
write_record() {
    rm -f "$1/$RECORD"
    printf 'project=%s\nbranch=%s\nbase=%s\nsent=%s\n' "$project" "$branch" "$base" "$sent" > "$1/$RECORD"
}

# plain_tree <directory>: regular files and directories only, and no git folder, whose configuration could run a program.
plain_tree() {
    find "$1" ! -type f ! -type d -delete
    find "$1" -iname .git -prune -exec rm -rf {} +
}

# give_tree <directory>: the agent's tree, copied into what the container receives.
give_tree() {
    [ "$(du -sk "$1" | cut -f1)" -le "$MAX_TREE_KB" ] || die "the directory is larger than $((MAX_TREE_KB / 1024)) MiB"
    cp -R -P "$1" "$work/in/tree"
    chmod -R u+rwX "$work/in/tree"
    plain_tree "$work/in/tree"
    rm -f "$work/in/tree/$RECORD"
}

# worker_turn: waits until fewer than CODE_MAX_PARALLEL of these runs are at work, and keeps the turn until the container
# is made. Runs apart from Claude Code sessions, which are counted by code-start.
worker_turn() {
    local lock="${TMPDIR:-/tmp}/talixio-code-worker.lock" until_s=$((SECONDS + SLOT_SECONDS)) id born now
    now="$(date +%s)"
    docker ps --all --filter label=talixio.code-worker --format '{{.ID}} {{.Label "talixio.code-started"}}' 2>/dev/null | while read -r id born; do
        [[ "$id" =~ ^[0-9a-f]{12,64}$ ]] && [[ "$born" =~ ^[0-9]{1,12}$ ]] && [ $((now - born)) -gt "$STALE_SECONDS" ] && docker rm --force --volumes "$id" >/dev/null 2>&1 || true
    done || true
    [ ! -L "$lock" ] || die "$lock is a symbolic link: refused"
    exec 9>>"$lock"
    while :; do
        ! command -v flock >/dev/null || flock -w 60 9 || die "another run is starting: try again"
        [ "$(docker ps --all --quiet --filter label=talixio.code-worker --filter status=created --filter status=running | wc -l)" -ge "$parallel" ] || return 0
        ! command -v flock >/dev/null || flock -u 9
        [ "$SECONDS" -lt "$until_s" ] || die "$parallel runs are already at work on $where: try again later"
        sleep 5
    done
}

# worker_run <take|try|send> <seconds>: runs the session script in that mode on what $work/in holds. Sets $status and
# leaves what it printed in $work/out; the container stays until the command ends, for what must come back.
worker_run() {
    local mode="$1" seconds="$2"
    { printf 'CODE_WORKER=%s\nCODE_REPO_URL=%s\nCODE_BRANCH=%s\nCODE_PROJECT=%s\n' "$mode" "$url" "$branch" "$project"
      printf 'CODE_MAX_MINUTES=%s\n' "$((seconds / 60))"; } >> "$work/in/session.env"
    max_parallel; has_image; worker_turn
    new_container --label talixio.code-worker="$mode" --label talixio.code-project="$project"
    disposable="$container"
    exec 9>&-
    docker cp "$work/in/." "$container:/run/talixio/" >/dev/null 2>"$work/err" || die "the files could not be copied in"
    rm -rf "$work/in"
    status=0
    limited "$((seconds + 60))" "$DOCKER_BIN" start --attach "$container" > "$work/out" 2>&1 || status=$?
    [ "$status" -ne 124 ] || die "nothing came back after $seconds seconds"
}

# said <key>: the value the session script printed for it, in its result block.
said() { sed -n '/^=== talixio-code result ===$/,$p' "$work/out" | sed -n "s/^$1: //p" | head -n 1; }
# result_text: the result block, as text; without one, the last lines printed.
result_text() {
    if grep -q '^=== talixio-code result ===$' "$work/out"; then sed -n '/^=== talixio-code result ===$/,$p' "$work/out" | sed 1d | head -c 30000 | plain
    else echo "(no result; the last lines:)"; tail -n 20 "$work/out" | cut -c1-300 | plain; fi
}
