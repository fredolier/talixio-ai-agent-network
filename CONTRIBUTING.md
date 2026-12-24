# Contributing

Thank you for your interest. The project is young: feedback from real use matters as much as
code.

## Reporting a problem, proposing an idea

Open an issue on GitHub, with:

- the version (`talixio-agent --version`) and the system;
- what you did, what you expected, what happened;
- the master's journal around the problem, **without any token or key**.

A security vulnerability is not reported in a public issue: see [SECURITY.md](SECURITY.md).

## Proposing a change

1. Read [docs/DESIGN.md](docs/DESIGN.md) (architecture, security model, decisions, open
   questions). For a substantial change, open an issue first: a decision already made and
   justified there is not undone in passing.
2. Write the change with its tests.
3. Update the documentation **in the same change**: `docs/DESIGN.md` if a mechanism or a
   decision changes, `releases.toml` if behaviour changes for the user, `README.md` (and
   `README.fr.md`) if the way to use it changes.
4. Check:

   ```bash
   cargo test
   ```

   ```bash
   cargo clippy --all-targets
   ```

   Continuous integration replays everything on Linux, macOS and Windows, and builds the static
   binary. If you touch the interface (`web/`), rebuild it (`npm ci && npm run build` in
   `web/`): `web/dist` is part of the repository and must match the sources.

## Project rules

- **Security comes first.** Everything is denied by default; a child never has more permissions
  than its parent; every tool call is checked again. Any new surface (tool, link message, API
  route, deployment mode, command) goes through a security review, summarised in
  `docs/DESIGN.md`.
- **A single binary**, with no mandatory dependency on the system.
- **Say what has not been tried.** A feature written and tested with fake programs is not
  "tried": the documentation makes the difference.
- **Language.** The repository is in English: documentation, new comments and new messages.
  Much of the existing code still carries French comments and messages; translate what you
  touch. The web interface is written in English with a French translation
  (`web/src/locales/fr/`): a new text needs both, and `npm run build` checks it.
- **Never a secret** in the repository, in an example configuration or in a journal.

## Code rules

The aim: a developer with a few years of experience finds their way in the code.

- **One subject, one place.** A file of `src/` holds one subject and says which in its first line; past about 1,000 lines it
  becomes a folder (`src/tools/`, `src/model/`). A pack holds one trade, a script does one thing.
- **Layers.** A route of `api.rs` or a tool of `tools/` checks the right, reads the request and calls the module of the
  subject, which holds the rules. The database is reached through `store.rs` alone, the secrets through `secrets.rs`, a
  model through `model/`, a child's process through `spawn.rs`.
- **No duplication.** Look for the function before writing it. What the commands of a pack share is in its `lib.py` or
  `lib.sh`, checked like them; a text shown in two places is written once.
- **No hard-coded value.** What depends on the installation is in the configuration (`config.rs`, with its default); a limit is
  a named constant next to what it limits, with its reason; providers, models and prices are in the catalogue. No name, address
  or project of a person or a customer: this repository is public.
- **Every change is tested, and all the tests pass**: what it must do, what it must refuse, the error in between. A bug fixed
  comes with the test that failed before; a security fix replays the attack. No test is removed or loosened to pass.
- **Coverage is measured**: `scripts/coverage.sh` gives the lines and the branches of each file that the tests go through. On
  2026-12-24: 86.9 % of the lines, 68.0 % of the branches. A change does not lower the figure of the file it touches; first the
  branches that refuse. What needs root, systemd or a real terminal (`service.rs`, `tui.rs`, part of `main.rs`) stays low.

## License of contributions

The project is licensed under [AGPL-3.0-only](LICENSE). By proposing a change, you agree that it
is published under this license, and you state that you have the right to propose it.
