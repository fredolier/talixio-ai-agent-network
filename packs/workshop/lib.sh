# Shared by the commands of this pack (sourced, never run). Everything here works on a copy of
# what an agent wrote: flat, plain files only, read by the same checks as `pack install`.
set -euo pipefail
export PATH=/usr/local/bin:/usr/bin:/bin LC_ALL=C RUST_BACKTRACE=0
NAME='^[a-z0-9][a-z0-9-]{0,39}$'

die() { echo "$ME: $*" >&2; exit 1; }
# what comes from a pack an agent wrote is shown as plain text, whatever it holds
plain() { tr -c '\11\12\40-\176' '?'; }

case "${TALIXIO_AGENT:-}" in /*) ;; *) die "this command is run by an agent of a Talixio Agent Network, not by hand" ;; esac
[ -x "$TALIXIO_AGENT" ] || die "the agent's own program is not where it says"

find "${TMPDIR:-/tmp}" -maxdepth 1 -name 'talixio-workshop.*' -user "$(id -u)" -mmin +30 -exec rm -rf {} + 2>/dev/null || true
installed="$(dirname "$(dirname "$(readlink -f "$0")")")"
work="$(mktemp -d "${TMPDIR:-/tmp}/talixio-workshop.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT

# take <directory> <label>: copies a pack directory into $work/<label>/<name> and reads it as
# `pack install` would. Sets name, version, id (64 hex digits) and shown (what it would grant).
take() {
    local dir="$1" label="$2" odd
    [ -d "$dir" ] && [ ! -L "$dir" ] || die "not a directory: give the directory of one pack"
    name="$(basename "$dir")"
    [[ "$name" =~ $NAME ]] || die "the directory of a pack bears the pack's name (lowercase letters, digits, dashes)"
    # a new pack never takes the name of one that exists: installing it would replace that one
    if [ "${NEW:-no}" = yes ] && { "$TALIXIO_AGENT" pack list 2>/dev/null | grep -q "^$name  (version " || [ -e "$installed/$name" ]; }; then
        die "\"$name\" is the name of a pack that already exists: a pack written here takes another name"
    fi
    odd="$(find "$dir" -mindepth 1 ! -type f | head -n 3 | plain)"
    [ -z "$odd" ] || die "a pack is flat: plain files only, no directory, no link (found: $(echo "$odd" | tr '\n' ' '))"
    [ ! -e "$dir/pack.lock" ] || die "a file named pack.lock is written by the installation, never by a pack"
    [ "$(find "$dir" -mindepth 1 -maxdepth 1 | wc -l)" -le 64 ] || die "more than 64 files"
    [ -z "$(find "$dir" -mindepth 1 -maxdepth 1 -size +2048k | head -n 1)" ] || die "a file larger than 2 MiB"
    mkdir -p "$work/$label/$name"
    find "$dir" -mindepth 1 -maxdepth 1 -type f -exec cp -P {} "$work/$label/$name/" \;
    [ -z "$(find "$work/$label/$name" -mindepth 1 ! -type f | head -n 1)" ] || die "the directory changed while it was read"
    chmod -R u+rwX,go-w "$work/$label/$name"
    "$TALIXIO_AGENT" pack show "$name" --from "$work/$label" > "$work/shown" 2>&1 || true
    [ "$(wc -c < "$work/shown")" -le 80000 ] || die "\"$name\": what it would grant is too long to show (shorten its descriptions and instructions)"
    shown="$(grep -v '^Source locale' "$work/shown" || true)"
    # the identifier is the third line of that output, and no other line may look like it
    id="$(sed -n '3s/^Identifiant : \([0-9a-f]\{64\}\)$/\1/p' <<< "$shown")"
    if [ -z "$id" ] || [ "$(grep -c '^Identifiant' <<< "$shown")" -ne 1 ]; then
        echo "$ME: \"$name\" is not a valid pack:" >&2
        { grep -v '^ *[0-9]*: \|^ *at \|^Stack backtrace' <<< "$shown" || true; } | sed -n '1,12p' | cut -c1-600 | plain >&2
        exit 1
    fi
    version="$(sed -n '1s/^.* (version \(.*\))$/\1/p' <<< "$shown")"
}

# status_of <entry>: sets status, when, full, version from the entry's status file, or status=unreadable
status_of() {
    local line=""
    status="unreadable"; when=""; full=""; sversion=""
    [ -f "$1/status" ] && [ ! -L "$1/status" ] || return 0
    line="$(head -c 300 "$1/status" | sed -n '1p')"
    if [[ "$line" =~ ^(submitted|accepted|refused)\ ([0-9]{1,12})\ ([0-9a-f]{64})\ ([A-Za-z0-9][A-Za-z0-9._-]{0,63})$ ]]; then
        status="${BASH_REMATCH[1]}"; when="${BASH_REMATCH[2]}"; full="${BASH_REMATCH[3]}"; sversion="${BASH_REMATCH[4]}"
    fi
}

# a shelf: a directory of the catalogue agent, made by these commands only
shelf_ok() {
    [ -d "$1" ] && [ ! -L "$1" ] || die "the shelf is a directory that exists"
}
