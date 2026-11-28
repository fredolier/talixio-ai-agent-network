# Pack "workshop": packs written by agents

Three roles and four commands so that agents prepare new packs, and you keep the last word.

- `workshop/author` writes a pack in its directory, from the description of a need. It gets the
  format and the rules as a file of its role, and `check-pack`, which reads a pack exactly as
  the installation would.
- `workshop/security` reads a pack and tries to refuse it. It reads only.
- `workshop/catalogue` keeps a shelf: `submit-pack` stores a copy of a pack under its
  identifier (the fingerprint of its content), the reviewers read that copy, and `rule-pack`
  records "accepted" or "refused" with the review. `list-shelf` shows the shelf, and says if a
  copy changed after it was ruled on.

Typical request to the master: "Have an author write a pack that does X, then give it to the
catalogue." The catalogue agent needs the right to create agents (the reviewers), read access
to where authors write, and write access to its shelf.

## What stays yours

Nothing here installs anything. The master cannot add a command to itself, and this pack does
not change that. An accepted pack is laid out under `<shelf>/accepted/<name>`. To use it, take
it out of the agents' reach first, then read and install from that copy, never from the shelf:

```bash
cp -R <shelf>/accepted/<name> /somewhere/yours/<name>
```

```bash
talixio-agent pack show <name> --from /somewhere/yours
```

```bash
talixio-agent pack install <name> --from /somewhere/yours
```

With the master in Docker: `docker cp <container>:/data/work/.../shelf/accepted/<name>
./yours/<name>`, then `TALIXIO_PACKS_FROM=./yours ./tools.sh pack show <name>` and `pack
install <name>`. The master takes the pack at its next start. Never use `--replace` with a pack
that comes from a shelf: it would replace a pack you already trust.

## What the shelf and the review are worth

Everything the shelf says was written by agents: "accepted", "unchanged", the review, the
identifier in it. The commands guard against slips (a copy changed after submission, a review
about another content, an acceptance over an objection, a name that is already a pack's), not
against an agent that means harm: an agent that holds these commands and may write the shelf
can make it say anything. The reviewers are models, and a pack written by a misled model can be
made to look harmless; a review is model output too, and may repeat what a pack planted.

So one thing only counts: your own reading, on your own copy. `pack show` prints every command,
every argument and every instruction; `pack show <name> --file <script>` prints a script. A
command of an installed pack runs with the rights of the master's account, outside any
container. For one-off work, prefer the `task` pack, where what a model wrote only ever runs
inside a closed container.

Keep the temporary directory of the master (`TMPDIR`, `/tmp` by default) out of every
directory you let agents write.
