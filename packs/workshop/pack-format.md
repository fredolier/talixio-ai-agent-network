# How a pack is written

A pack is one flat directory, named like the pack (lowercase letters, digits, dashes). It holds
`pack.toml`, the scripts of its commands, and the text or configuration files they need. No
subdirectory, no link, 64 files and 2 MiB per file at most. File names: letters, digits, `.`,
`-`, `_`, never starting with `.` or `-`.

## pack.toml

```toml
name = "wordcount"            # the directory's name
version = "1"
description = "One line: what the pack is for."
guide = "guide.md"            # optional: a file of the pack the operator reads before installing

[[command]]
program = "count-words"       # a file of the pack
description = "One line: what it does, for the agent that will call it."
args = ["{read}"]             # every argument is fixed in advance, see below
# timeout = 600               # seconds, only if slower than two minutes (1800 at most)
# secrets = ["WORDCOUNT_TOKEN"]   # variables the operator may fill; named <PACK>_...
# env = ["WORDCOUNT_URL"]         # plain settings that go with a secret (only next to `secrets`)

[[role]]
name = "counter"
description = "One line: what an agent of this role does."
instructions = """
What the agent must do, step by step, with its commands, and what it must report.
"""
commands = ["count-words"]    # commands of this pack; "otherpack/program" for another installed pack
# files = ["settings.conf"]   # files of this pack the agent may read or copy with role_file
# model = "main"              # advised, optional
```

Arguments. Each entry of `args` is one argument: a fixed word, or a slot. `{read}`: a path the
agent may read. `{write}`: a path the agent may write. `*`: one free word that never starts with
a dash. A free tail (`**`) and an entry starting with `-` are refused in a pack. To accept one
or two words, declare the command twice, once per shape. Give the narrowest shape that does the
job: a fixed word is better than `*`, `{read}` is better than `{write}`.

## A command

A command runs with the rights of the agent's account, outside any container, each time an
agent calls it: it is the one place where a mistake becomes a hole. Write it so that the
arguments cannot change what it does.

- First line `#!/bin/bash`, then `set -euo pipefail`, then `export PATH=/usr/local/bin:/usr/bin:/bin LC_ALL=C`.
- Check the number of arguments and the shape of each one (a pattern, a length) before use.
- Quote every variable (`"$1"`). Put `--` before paths given to a tool. Never `eval`, never
  build a command line from an argument, never run what a file says.
- Read files as data. Do not follow links unless the job is to follow them (`[ ! -L "$f" ]`).
- No network unless the pack exists for it; then to an address the operator sets (`env`), never
  one taken from an argument or from a file.
- Temporary files in a directory made by `mktemp -d`, removed by `trap ... EXIT`.
- Bound what is printed (`head -c`), and print text only.
- No secret in the pack. A token is a `secrets` variable the operator fills.
- Do not install anything, do not change permissions, do not write outside the `{write}` path.

## Instructions of a role

Plain text, 20 000 characters at most. Say what the agent does, with which command, what it
must not do, and what it reports. An agent of the role reads nothing else from the pack unless
the role lists `files`.

## Before you hand it over

Run `check-pack <directory>`: it reads the pack as the installation would. Correct until it
says "well-formed", then read its "places to read" and remove what the job does not need.
