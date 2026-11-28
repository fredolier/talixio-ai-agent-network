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
not change that. An accepted pack is laid out under `<shelf>/accepted/<name>`. To use it:

```bash
talixio-agent pack show <name> --from <shelf>/accepted
```

```bash
talixio-agent pack install <name> --from <shelf>/accepted
```

With the master in Docker, take the directory out of its volume first (`docker cp
<container>:/data/work/.../shelf/accepted ./accepted`), then
`TALIXIO_PACKS_FROM=./accepted ./tools.sh pack install <name>`. The master takes the pack at
its next start.

## What the review is worth

Read the pack yourself before installing it: `pack show` prints every command, every argument
and every instruction, and `--file` prints a script. Compare the identifier with the one in the
review. The reviewers are models: they catch much, not everything, and a pack written by a
misled model can be made to look harmless. A command of an installed pack runs with the rights
of the master's account, outside any container. For one-off work, prefer the `task` pack, where
what a model wrote only ever runs inside a closed container.

The shelf is a directory the catalogue agent can write: the commands check that a copy is still
the one that was submitted (its identifier), and you check the identifier once more when you
install. That check, not the shelf, is what you rely on.
