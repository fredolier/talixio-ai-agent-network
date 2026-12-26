# What the operator decided for a project and its runs, for the commands of the "code" pack that start a container.
# Sourced after lib.sh, never run.

project_name() { [[ "$1" =~ ^[a-z0-9][a-z0-9_-]{0,39}$ ]] || die "a project name is made of lowercase letters, digits, _ and -"; }

# branch_for <topic>: the branch of the work. A topic makes a new one; a branch already pushed is continued. Sets $branch
# and $continue.
branch_for() {
    continue=0
    if [[ "$1" =~ ^fleet/[a-z0-9][a-z0-9-]{0,39}-[0-9]{8}-[0-9]{4}$ ]]; then
        continue=1; branch="$1"
    else
        [[ "$1" =~ ^[a-z0-9][a-z0-9-]{0,39}$ ]] || die "a topic is made of lowercase letters, digits and dashes (it names the branch); or give an earlier session's branch fleet/<topic>-<date> to continue it"
        branch="fleet/$1-$(date -u +%Y%m%d-%H%M)"
    fi
}

# branch_name <name>: whether git takes it as a branch and no program as an option
branch_name() { [[ "$1" =~ ^[A-Za-z0-9][A-Za-z0-9._/-]{0,99}$ ]] && [[ "$1" != *..* && "$1" != *//* && "$1" != */ && "$1" != *.lock && "$1" != *. && "$1" != */.* ]]; }

# find_project: a project that is not in the list but whose repository belongs to an account the operator opened
# (name=https://…/account/*) joins it, for this run, with that line's rules. The list itself wins: a repository named there
# keeps its rules whatever name it is asked by. Sets $project and $CODE_PROJECTS.
find_project() {
    local entries entry found
    LISTED_PROJECTS="${CODE_PROJECTS:-}"
    case "${CODE_PROJECTS:-}" in *'/*'* | *'|chosen'*) ;; *) return 0 ;; esac
    IFS=';' read -r -a entries <<< "$CODE_PROJECTS"
    for entry in ${entries[@]+"${entries[@]}"}; do
        # one that a person chose is looked at again: a line written since may refuse it
        [ "${entry%%=*}" != "$project" ] || [[ "$entry|" = *'|chosen|'* ]] || return 0
    done
    found="$("$here/code-repos" "$project" 2>"$work/err")" || die "$(tail -n 1 "$work/err" | cut -c1-600 | plain)"
    project="${found%%=*}"; project_name "$project"
    CODE_PROJECTS="$found"
}

# forge_name <host>: the one form of a forge's name, whatever way it is written, as host_of in code-repos.
# With tr, not ${1,,}: macOS has bash 3.2.
forge_name() { local name; name="$(printf '%s' "$1" | tr '[:upper:]' '[:lower:]')"; name="${name%:443}"; printf '%s' "${name#www.}"; }

# git_token: the token of this project alone. CODE_GIT_TOKEN is one token for every project, or a list
# name=token;host=token: a project's own first, then its forge's. A forge never receives the token of another one.
# After project_rules, whose rule token=<project> names the project whose token serves this one too: on the same forge only.
# Sets CODE_GIT_TOKEN.
git_token() {
    local project="$1" host forge entries entry own="" forges=""
    [ -n "${CODE_GIT_TOKEN:-}" ] || die "no git token was given to this command (CODE_GIT_TOKEN): this is for the operator"
    [[ "$CODE_GIT_TOKEN" = *=* ]] || return 0
    host="${url#https://}"; host="${host%%/*}"
    if [ -n "$tokenof" ]; then
        IFS=';' read -r -a entries <<< "${LISTED_PROJECTS:-${CODE_PROJECTS:-}}"
        for entry in ${entries[@]+"${entries[@]}"}; do
            [[ "$entry" != "$tokenof=https://$host/"* ]] || own=1
        done
        [ -n "$own" ] || die "project \"$project\" uses the token given for \"$tokenof\", which is no longer a project on $host: this is for the operator"
        own=""; project="$tokenof"
    elif [ -n "$chosen" ]; then
        project=""   # a token given to an operator's project of that name is not for this one
    fi
    forge="$(forge_name "$host")"
    IFS=';' read -r -a entries <<< "$CODE_GIT_TOKEN"
    for entry in ${entries[@]+"${entries[@]}"}; do
        if [ "${entry%%=*}" = "$project" ]; then own="${entry#*=}"
        elif [ "$(forge_name "${entry%%=*}")" = "$forge" ]; then forges="${entry#*=}"; fi
    done
    CODE_GIT_TOKEN="${own:-$forges}"
    [ -n "$CODE_GIT_TOKEN" ] || die "no git token for project \"$project\" nor for $host in CODE_GIT_TOKEN: this is for the operator"
}

# small_file <path> <what it is>
small_file() {
    [ -f "$1" ] && [ ! -L "$1" ] || die "$2 is a plain file: give its path"
    [ "$(wc -c < "$1")" -le 65536 ] || die "$2 is larger than 64 KiB"
    [ -s "$1" ] || die "$2 is empty"
}

# project_rules <project>: its address and its rules. Sets $url, $client, $europe, $worker, $ask, $ci, $projlive, $projmax,
# $projpr, $projemail, $from (the branch its work starts from, empty: the default one), $companion, $tokenof, $chosen, $number, $merge and $forge; dies
# when the list does not hold it, or when the person closed it.
project_rules() {
    local project="$1" entries entry flags flag
    # the project's address: from the operator's list, never from the agent
    url=""
    IFS=';' read -r -a entries <<< "${CODE_PROJECTS:-}"
    for entry in ${entries[@]+"${entries[@]}"}; do
        [ "${entry%%=*}" = "$project" ] && url="${entry#*=}"
    done
    [[ "$url" != *'/*'* ]] || die "\"$project\" opens a whole account: name one of its repositories"
    [ -n "$url" ] || die "no project \"$project\" in the operator's list (CODE_PROJECTS): ask your parent which projects exist (code-status lists them)"
    # the operator's rules for this project, after the address: name=https://…|client|client=claude|europe|worker|ask=N|max=N|pr=draft|gitlab|ci|email=…|base=…|companion|merge
    client=""; europe=0; ask=30; projmax=""; projpr=""; forge=""; projemail=""; ci=""; worker=""; from=""; companion=""; tokenof=""; chosen=""; number=""; merge=""; local never=""
    LIVE_IDLE=30; projlive=""   # a live session ends after so many minutes without a message, unless live=N says otherwise
    IFS='|' read -r -a flags <<< "$url"; url="${flags[0]}"
    for flag in ${flags[@]+"${flags[@]:1}"}; do
        case "$flag" in
            live) projlive="$LIVE_IDLE" ;;
            live=[1-9] | live=[1-9][0-9] | live=[1-4][0-9][0-9]) projlive="${flag#live=}" ;;
            # sessions of the project may stay open and keep their memory: they never end for want of a message
            companion) companion=1 ;;
            base=*) from="${flag#base=}"; branch_name "$from" || die "CODE_PROJECTS: \"$flag\" is not a branch name: this is for the operator" ;;
            worker) worker=1 ;;               # agents of the cluster may code on it themselves (code-take, code-try, code-send)
            client) client=closed ;;
            client=claude) client=claude ;;   # the owner lets that client's code go through Claude Code on their subscription
            ask=off) ask=0 ;;                 # minutes a question of the session waits for an answer on the assistant's board
            ask=[1-9] | ask=[1-9][0-9] | ask=1[01][0-9] | ask=120) ask="${flag#ask=}" ;;
            europe) europe=1 ;;
            # written by the master from what the person chose in the assistant (src/projects.rs)
            closed) die "project \"$project\" is closed to sessions: a person opens it again in the assistant, with \"+ Git repository\"" ;;
            chosen) chosen=1 ;;   # its line is that choice, not the operator's
            token=*) tokenof="${flag#token=}"; project_name "$tokenof" ;;
            id=*) [[ "${flag#id=}" =~ ^[0-9]{1,18}$ ]] || die "CODE_PROJECTS: \"$flag\" is not a repository's number: this is for the operator"; number="${flag#id=}" ;;
            max=[1-9] | max=1[0-6]) projmax="${flag#max=}" ;;
            # the fleet merges the pull request a session asks for, once its checks passed. merge=<project>, merge=-<project>: what the
            # person chose for that one, written by the master (src/merges.rs). A no is stronger than any yes.
            merge | "merge=$project") merge=1 ;;
            merge=off | "merge=-$project") never=1 ;;
            merge=-[a-z0-9]* | merge=[a-z0-9]*) project_name "$(printf '%s' "${flag#merge=}" | sed 's/^-//')" ;;
            pr=draft | pr=ready | pr=off) projpr="${flag#pr=}" ;;
            gitlab | github) forge="$flag" ;;
            ci) ci=1 ;;                       # its sessions may change the files that drive the CI (put back otherwise)
            # who the commits are by: an address the forge knows ties them to that account (the name stays Talixio Fleet)
            email=*) [[ "${flag#email=}" =~ ^[A-Za-z0-9._%+-]{1,64}@[A-Za-z0-9.-]{1,190}$ ]] && projemail="${flag#email=}" \
                     || die "CODE_PROJECTS: \"$flag\" is not an email address: this is for the operator" ;;
            *) die "CODE_PROJECTS: \"$flag\" is not a project rule (client, client=claude, europe, live, live=N, worker, ask=N|off, max=N, pr=draft|ready|off, gitlab, ci, email=…, base=…, companion, merge, merge=off, closed): this is for the operator" ;;
        esac
    done
    [ -z "$companion" ] || projlive=0
    # never a client's: what goes into their branch is theirs to decide
    [ -z "$never$client" ] && [ "$europe" = 0 ] || merge=""
    [[ "$url" =~ ^https://[a-z0-9.-]+(:[0-9]{1,5})?/[A-Za-z0-9._/-]+$ ]] || die "the operator's address for \"$project\" is not an https address of a git repository"
}

# what a project's tools fetch from: a live session, which always has a list of hosts, gets these besides the operator's.
# Without github.com, api.github.com nor crates.io: writing there needs no more than a token someone planted. Nor Go's proxy, which
# fetches whatever address it is given. It narrows the ways out, it does not close them: npm takes publications too.
USUAL_HOSTS="registry.npmjs.org registry.yarnpkg.com pypi.org files.pythonhosted.org repo.packagist.org codeload.github.com raw.githubusercontent.com objects.githubusercontent.com index.crates.io static.crates.io static.rust-lang.org"

# way_out: the hosts a run may reach (CODE_EGRESS_HOSTS). Sets $egress and $netcap.
way_out() {
    # the session's way out (optional): only these hosts, through a proxy in the container, which
    # then needs NET_ADMIN to set its own firewall (its network namespace only, never the host's)
    [ -z "${live:-}" ] || CODE_EGRESS_HOSTS="${CODE_EGRESS_HOSTS:+$CODE_EGRESS_HOSTS,}${USUAL_HOSTS// /,}"
    egress=""; netcap=() # expanded as ${netcap[@]+…}: bash 3.2 (macOS) calls an empty array unbound under set -u
    if [ -n "${CODE_EGRESS_HOSTS:-}" ]; then
        IFS=', ' read -r -a hosts <<< "$CODE_EGRESS_HOSTS"
        for h in ${hosts[@]+"${hosts[@]}"}; do
            [ -n "$h" ] || continue
            [[ "$h" =~ ^\.?[a-z0-9]([a-z0-9-]{0,62}\.)*[a-z0-9-]{1,63}(:[0-9]{1,5})?$ ]] || die "CODE_EGRESS_HOSTS: \"$h\" is not a host name: this is for the operator"
            egress="${egress:+$egress,}$h"
        done
        netcap=(--cap-add=NET_ADMIN)
    fi
}

# pull_request: whether a pushed branch gets one, and on which forge. Sets $openpr and $forge; after project_rules.
pull_request() {
    # a pull request for the branch once pushed (optional, GitHub only): draft or ready; merging stays a person's, unless they opened it (rule merge)
    openpr=""
    case "${CODE_OPEN_PR:-}" in
        "" | off) ;;
        draft | ready) openpr="$CODE_OPEN_PR" ;;
        *) die "CODE_OPEN_PR is draft, ready or off: this is for the operator" ;;
    esac
    case "$projpr" in "") ;; off) openpr="" ;; *) openpr="$projpr" ;; esac
    [ -n "$openpr" ] || merge=""
    [ -n "$forge" ] || { [[ "$url" =~ ^https://gitlab\.com/ ]] && forge=gitlab || forge=github; }
}
