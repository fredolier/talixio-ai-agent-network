# Sessions that stay open, and the person's Claude sign-in that live sessions share. Sourced by code-start after
# project.sh, never run.
#
# One sign-in serves every live session of that Docker, in a volume of its own. Claude Code renews it under a lock kept
# beside it: sessions that use the same volume renew it in turn, where copies would end each other's. What a session
# remembers (its conversation, its notes) is in another volume, one per session name: no session reads another one's.
SIGN_IN=talixio-code-login
SIGN_IN_AT=/home/agent/.signin
ACCOUNT=talixio-code-account   # a volume no session ever mounts: its label says whose sign-in the person made
ACCOUNT_FORM='^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$'
MEMORY_AT=/home/agent/.claude
COMPANION=companion   # the name whose memory is where the first companions had it, with their sign-in

# open_names: the branch and the memory of an open session, from its name ($topic). A branch already pushed gives its name.
# Sets $branch, $continue (its branch is taken up when it exists, whatever made it) and $memory.
open_names() {
    topic="${topic#fleet/}"; branch="fleet/$topic"; continue=0
    memory="talixio-code-memory-$project.$topic"   # neither name holds a dot
    [ "$topic" != "$COMPANION" ] || memory="$SIGN_IN-$project"
}

# open_place: one container per name, and no more open sessions than the machine holds: one for each GiB of its memory,
# less one for itself. Clears away what the container before left, unless the forge did not get its work: those are in $kept.
open_place() {
    local here_too=(--filter "label=talixio.code-project=$project" --filter "label=talixio.code-branch=$branch") known most memory_bytes
    known="$(docker ps --all --format '{{.Label "talixio.code"}}' "${here_too[@]}" --filter status=created --filter status=running --filter status=restarting | head -n 1)"
    if [ -n "$known" ]; then
        echo "session $known already runs on project $project, branch $branch: nothing was started, and it did not receive this brief. The owner talks to it in the Claude app (code-status $known gives its address)."
        exit 0
    fi
    memory_bytes="$(docker info --format '{{.MemTotal}}' 2>/dev/null)"; [[ "$memory_bytes" =~ ^[0-9]{1,15}$ ]] || memory_bytes=0
    most=$((memory_bytes / 1073741824 - 1)); [ "$most" -ge 1 ] || most=1
    [ "$open" -lt "$most" ] || die "$open sessions are already open on $where, all its memory holds: stop one first (code-status lists them, code-stop <id> ends one; its work and its memory stay)"
    known="$(docker ps --all --quiet "${here_too[@]}" --filter status=exited --filter status=dead)"
    kept="$(docker ps --all --quiet "${here_too[@]}" --filter "exited=$KEPT")"
    [ -z "$kept" ] || known="$(grep -vxF "$kept" <<< "$known" || true)"
    # shellcheck disable=SC2086
    [ -z "$known" ] || docker rm --force $known >/dev/null 2>&1 || true
}

# keep_memory: the volume of this session's memory, marked with the repository it is about: another one that takes the same name
# later never reads that conversation.
keep_memory() {
    local repository marked
    repository="${url#https://}"; repository="$(printf '%s' "${repository%.git}" | tr '[:upper:]' '[:lower:]')"
    [ -z "$chosen" ] || repository="${repository%%/*}#$number"   # the forge's number, which a new name does not change
    if marked="$(docker volume inspect --format '{{index .Labels "talixio.code-repository"}}' "$memory" 2>/dev/null)"; then
        [ "$marked" != "<no value>" ] || marked=""
        # one made before 0.75.0 has no mark: it cannot be that of a repository chosen since
        if [ -n "$marked" ] || [ -n "$chosen" ]; then
            [ "$marked" = "$repository" ] || die "the memory of the session \"$topic\" of \"$project\" is about another repository: give this session another name, or the owner clears it with fleet-live-login.sh --forget $project"
        fi
    else
        docker volume create --label "talixio.code-repository=$repository" "$memory" >/dev/null || die "the volume of the session's memory could not be made"
    fi
}

# known_account: whose sign-in it must be, noted when the person made it. Every live session can write in the sign-in's volume:
# a misled one could leave another account's there, and the next sessions would open in its owner's app. Sets $account.
known_account() {
    account="$(docker volume inspect --format '{{index .Labels "talixio.code-account"}}' "$ACCOUNT" 2>/dev/null)" || account=""
    [[ "$account" =~ $ACCOUNT_FORM ]] || die "whose Claude sign-in $where holds is not known: the owner runs fleet-live-login.sh there, which asks them"
}

# note_account: notes whose sign-in was just moved: until then, only the sessions of its one project could write to it
note_account() {
    account="$(docker run --rm --cap-drop=ALL --security-opt=no-new-privileges --user 65532:65532 --pull=never --tmpfs=/tmp --env HOME=/home/agent \
        --mount "type=volume,src=$SIGN_IN,dst=$SIGN_IN_AT" --entrypoint timeout "$image" --kill-after=5 200 sh /usr/local/lib/talixio/account.sh "$SIGN_IN_AT/claude" 2>/dev/null </dev/null)" || account=""
    [[ "$account" =~ $ACCOUNT_FORM ]] || return 0   # known_account says what to do
    docker volume rm "$ACCOUNT" >/dev/null 2>&1 || true
    docker volume create --label "talixio.code-account=$account" "$ACCOUNT" >/dev/null 2>&1 || true
}

# share_sign_in: the sign-in is there, or one made for a single project before 0.71.0 becomes everybody's. Moved, never
# copied: two copies would each renew it, and end the other's. Under the lock of code-start: nothing a
# session left there may hold it for long.
share_sign_in() {
    local old held="" holder
    ! docker volume inspect "$SIGN_IN" >/dev/null 2>&1 || return 0
    while read -r old; do
        [[ "$old" =~ ^$SIGN_IN-[a-z0-9][a-z0-9_-]{0,39}$ ]] || continue
        holder="$(docker ps --format '{{.Label "talixio.code"}}' --filter volume="$old" | head -n 1)"
        [ -z "$holder" ] || { held="$holder"; continue; }
        docker volume create --label talixio.code-login=shared "$SIGN_IN" >/dev/null 2>&1 || die "the volume of the sign-in could not be made"
        # as the account of the sessions: a link one of them left leads nowhere it could not go itself
        # shellcheck disable=SC2016
        if docker run --rm --network none --cap-drop=ALL --security-opt=no-new-privileges --user 65532:65532 --pull=never --entrypoint timeout \
            --mount "type=volume,src=$old,dst=$MEMORY_AT" --mount "type=volume,src=$SIGN_IN,dst=$SIGN_IN_AT" "$image" --kill-after=5 60 sh -c '
                umask 077; cd "$1" && [ -f .credentials.json ] && [ ! -L .credentials.json ] && mkdir "$2/new" || exit 1
                for f in .credentials.json .claude.json settings.json; do [ ! -f "$f" ] || [ -L "$f" ] || cp "$f" "$2/new/$f" || exit 1; done
                mv "$2/new" "$2/claude" && rm .credentials.json' _ "$MEMORY_AT" "$SIGN_IN_AT" >/dev/null 2>&1 </dev/null; then
            note_account
            echo "The Claude sign-in made for one project now serves every project."
            return 0
        fi
        docker volume rm "$SIGN_IN" >/dev/null 2>&1 || true
    done <<< "$(docker volume ls --quiet --filter label=talixio.code-login)"
    [ -z "$held" ] || die "the owner's Claude sign-in is still held by the session $held, started by an earlier version: code-stop $held, start this one, then start that one again (it finds its conversation)"
    die "nobody has signed Claude Code in on $where: the owner runs fleet-live-login.sh there, once for all projects"
}
