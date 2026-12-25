#!/bin/sh
# Whose Claude sign-in is in a folder (account.js), renewed first by Claude Code when its access has ended: it lasts a few
# hours, and no session may have run since. Run as the sessions' account, in a container of the pack's image.
# account.sh <sign-in folder> [who|read]     read: only gives the sign-in itself
# Any session may have written what is there: a plain file of a sign-in's size is read, within a few seconds, or nothing.
lib="${TALIXIO_CODE_LIB:-/usr/local/lib/talixio}"
take() {
    # shellcheck disable=SC2016
    timeout --kill-after=1 5 sh -c '[ -f "$1" ] && [ ! -L "$1" ] && [ "$(stat -c %s "$1")" -le 65536 ] && head -c 65536 "$1"' _ "$1/.credentials.json" 2>/dev/null
}
ask() { take "$1" | node "$lib/account.js" "${2:-}"; }
if [ "${2:-}" = read ]; then take "$1"; exit; fi
ask "$@"; code=$?
[ "$code" -eq 2 ] && take "$1" >/dev/null || exit "$code"
# a question of one word, from an empty folder, with settings no session wrote: nothing of a project goes to an account not known yet
empty="$(mktemp -d)" && cd "$empty" || exit 3
CLAUDE_CONFIG_DIR="$empty" CLAUDE_SECURESTORAGE_CONFIG_DIR="$1" timeout --kill-after=5 90 claude -p --model haiku "Answer with the word ok." </dev/null >/dev/null 2>&1
cd / && rm -rf "$empty"
ask "$@"
