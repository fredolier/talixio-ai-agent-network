# Sessions that stay open, and the person's Claude sign-in that live sessions share. Sourced by code-start after
# project.sh, never run.
#
# One sign-in serves every live session of that Docker, in a volume of its own. Claude Code renews it under a lock kept
# beside it: sessions that use the same volume renew it in turn, where copies would end each other's. What a session
# remembers (its conversation, its notes) is in another volume, one per session name: no session reads another one's.
SIGN_IN=talixio-code-login
SIGN_IN_AT=/home/agent/.signin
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
# less one for itself. Clears away what the container before left: its work was pushed as it went.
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
    # shellcheck disable=SC2086
    [ -z "$known" ] || docker rm --force $known >/dev/null 2>&1 || true
}

# share_sign_in: the sign-in is there, or one made for a single project before 0.71.0 becomes everybody's. Moved, never
# copied: two copies would each renew it, and end the other's. Under the lock of code-start.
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
        if docker run --rm --network none --cap-drop=ALL --security-opt=no-new-privileges --user 65532:65532 --pull=never --entrypoint sh \
            --mount "type=volume,src=$old,dst=$MEMORY_AT" --mount "type=volume,src=$SIGN_IN,dst=$SIGN_IN_AT" "$image" -c '
                umask 077; cd "$1" && [ -f .credentials.json ] && [ ! -L .credentials.json ] && mkdir "$2/new" || exit 1
                for f in .credentials.json .claude.json settings.json; do [ ! -f "$f" ] || [ -L "$f" ] || cp "$f" "$2/new/$f" || exit 1; done
                mv "$2/new" "$2/claude" && rm .credentials.json' _ "$MEMORY_AT" "$SIGN_IN_AT" >/dev/null 2>&1 </dev/null; then
            echo "The Claude sign-in made for one project now serves every project."
            return 0
        fi
        docker volume rm "$SIGN_IN" >/dev/null 2>&1 || true
    done <<< "$(docker volume ls --quiet --filter label=talixio.code-login)"
    [ -z "$held" ] || die "the owner's Claude sign-in is still held by the session $held, started by an earlier version: code-stop $held, start this one, then start that one again (it finds its conversation)"
    die "nobody has signed Claude Code in on $where: the owner runs fleet-live-login.sh there, once for all projects"
}
