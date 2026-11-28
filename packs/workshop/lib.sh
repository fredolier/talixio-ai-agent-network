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
work="$(mktemp -d "${TMPDIR:-/tmp}/talixio-workshop.XXXXXXXX")"
trap 'rm -rf "$work"' EXIT

# take <directory> <label>: copies a pack directory into $work/<label>/<name> and reads it as
# `pack install` would. Sets name, version, id (64 hex digits) and shown (what it would grant).
take() {
    local dir="$1" label="$2" odd
    [ -d "$dir" ] && [ ! -L "$dir" ] || die "not a directory: give the directory of one pack"
    name="$(basename "$dir")"
    [[ "$name" =~ $NAME ]] || die "the directory of a pack bears the pack's name (lowercase letters, digits, dashes)"
    odd="$(find "$dir" -mindepth 1 ! -type f | head -n 3 | plain)"
    [ -z "$odd" ] || die "a pack is flat: plain files only, no directory, no link (found: $(echo "$odd" | tr '\n' ' '))"
    [ "$(find "$dir" -mindepth 1 -maxdepth 1 | wc -l)" -le 64 ] || die "more than 64 files"
    [ "$(du -sk "$dir" | cut -f1)" -le 8192 ] || die "a pack larger than 8 MiB"
    mkdir -p "$work/$label/$name"
    find "$dir" -mindepth 1 -maxdepth 1 -type f -exec cp -P {} "$work/$label/$name/" \;
    [ -z "$(find "$work/$label/$name" -mindepth 1 ! -type f | head -n 1)" ] || die "the directory changed while it was read"
    chmod -R u+rwX,go-w "$work/$label/$name"
    if ! shown="$("$TALIXIO_AGENT" pack show "$name" --from "$work/$label" 2>&1 | grep -v '^Source locale' | head -c 60000)" || ! grep -q '^Identifiant : [0-9a-f]\{64\}$' <<< "$shown"; then
        echo "$ME: \"$name\" is not a valid pack:" >&2
        grep -v '^ *[0-9]*: \|^ *at \|^Stack backtrace' <<< "$shown" | head -n 12 | cut -c1-600 | plain >&2
        exit 1
    fi
    id="$(sed -n 's/^Identifiant : \([0-9a-f]\{64\}\)$/\1/p' <<< "$shown" | head -n 1)"
    version="$(sed -n '1s/^.* (version \(.*\))$/\1/p' <<< "$shown")"
}

# a shelf: a directory of the catalogue agent, made by these commands only
shelf_ok() {
    [ -d "$1" ] && [ ! -L "$1" ] || die "the shelf is a directory that exists"
}
