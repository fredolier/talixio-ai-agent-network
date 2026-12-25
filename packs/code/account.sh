#!/bin/sh
# Whose Claude sign-in is in a folder (account.js), renewed first by Claude Code when its access has ended: it lasts a few
# hours, and no session may have run since. Run as the sessions' account, in a container of the pack's image.
# account.sh <sign-in folder> [who]
lib="${TALIXIO_CODE_LIB:-/usr/local/lib/talixio}"
ask() { head -c 65536 "$1/.credentials.json" 2>/dev/null | node "$lib/account.js" "${2:-}"; }
ask "$@"; code=$?
[ "$code" -eq 2 ] && [ -f "$1/.credentials.json" ] || exit "$code"
# a question of one word, from an empty folder, with settings no session wrote: nothing of a project goes to an account not known yet
empty="$(mktemp -d)" && cd "$empty" || exit 3
CLAUDE_CONFIG_DIR="$empty" CLAUDE_SECURESTORAGE_CONFIG_DIR="$1" timeout 90 claude -p --model haiku "Answer with the word ok." </dev/null >/dev/null 2>&1
cd / && rm -rf "$empty"
ask "$@"
