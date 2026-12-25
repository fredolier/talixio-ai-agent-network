# Pack "debian": an infrastructure agent's tools, on the fleet's admin machine

The general tools an infrastructure agent needs to run a fleet of machines from its **admin machine**, an instance of
talixio-debian (talixio-cli, talixio-monit, the talixio-debian checkout and its host
configurations). The agent reads freely; it changes something only through one shell command, simulated first, then
carried out once a person approved that very run.

- `debian-look [path]`: what the admin machine is (system, talixio packages, groups of machines, the checkout and its
  last commits); with a path, a directory or a file of the checkout (`DEBIAN_ROOT`) or of talixio's configuration
  (`/etc/talixio`, `/etc/talixio-cli`, `/var/lib/talixio-cli/inventory`, `~/.config/talixio-cli`). Never a file that looks like a key or a secret.
- `debian-discover [machine]`: the machines the admin machine knows and its network neighbours; with a machine, that
  machine read over ssh **from the admin machine**, only if the admin machine already knows its host key (a new key is
  never accepted: the person checks it and adds it).
- `debian-simulate "<command>"`: syntax check, dry run when one is known (`apt-get -s`, `systemctl status`,
  `talixio-cli backup:enroll --check`, and `--dry-run` for `machine:apply`, `client:apply`, `apt:setup`, `apt:enable` and
  `mail:setup`), recorded in the journal.
- `debian-run "<command>"` (**approval**): refused unless the exact command was simulated within the hour and has not
  run since; the person sees the command as it is and says yes or no; start, exit code and an output fingerprint go to
  the journal.
- `debian-propose <path> <file>`: what would change in one configuration file (yaml, json, toml, ini, conf, md) of the
  checkout or of talixio's configuration, or a new file there. Changes nothing. Refused on or beside a line that holds a
  secret, and past 60 lines.
- `debian-apply <path> <proposal> "|<line>"...` (**approval**): writes that file. Its arguments are the lines that change,
  so the approval shows them; refused if they are not the proposal's or if the file changed since. The file as it was goes
  to `~/.talixio-fleet/before/`. It then takes effect with a command of its own (`talixio-cli machine:apply …`), simulated
  and approved apart. The account must be allowed to write the file: that is the operator's choice, and a copy of
  talixio-cli's configuration made by `fleet-admin-host.sh` is a copy (a change there does not reach the original).
- Role `debian/operator`: the reference infrastructure agent (inventory, questions to the person, updates, CVEs,
  backups, security). A team role made by the staffing architect starts from it (`from = "debian/operator"`) to keep
  the ssh key.

## Setting it up

From talixio-security 1.10.0, talixio-debian does steps 1 and 2 itself: the section `team:` of the admin machine's
configuration (its `docs/team-access.md`). The account is then `talixio-team`, talixio-cli runs as
`sudo -u talixio talixio-team-cli …` (a closed list of its commands), and the inventory is read, not written. Before that version:

`scripts/setup/fleet-admin-host.sh` does steps 1 and 2 on the admin machine, and `scripts/setup/fleet-install.sh --admin`
also step 3 (see `docs/GETTING-STARTED.md`). By hand:


1. On the admin machine, an account for the team (for example `fleet`), with talixio-cli's configuration readable. Give
   it `sudo` only for what the team may do (for example `apt-get`, `systemctl restart`, `talixio-cli`), never a shell.
   Its own `~/.ssh` holds the key it uses to reach the fleet's machines, and their host keys in `known_hosts`.
2. A key pair for the master: its public key in that account's `authorized_keys`.
3. On the master, for the `debian/*` commands: the secret `DEBIAN_SSH_KEY` (the private key file, base64 on one
   line) and the settings `DEBIAN_SSH_HOST` (`fleet@admin.example`, or `user@host:port`), `DEBIAN_SSH_HOSTKEY` (the admin
   machine's public host key, `ssh-ed25519 AAAA...`, as `ssh-keyscan` prints it, without the host name) and, for
   `debian-look`, `debian-propose` and `debian-apply`, `DEBIAN_ROOT` (the talixio-debian checkout on the admin machine).

One admin machine per fleet: for a client's fleet, install the pack a second time under another name, with that
fleet's admin machine and key.

## The journal

`~/.talixio-fleet/journal.tsv` on the admin machine, one line per event: time, `simulate` / `start` / `end`, SHA-256 of
the command, then the command (base64) or `exit=<code> output=<fingerprint>`; `propose` / `apply`, the proposal, then the
file (base64). The master's own journal records each
approval (who asked, who answered, the command). Together they say what ran, when, on whose yes.

## What an operator should know

All these commands, the reading ones included, hold the same SSH key. The approval is asked by the master's gate, for the
command `debian-run` or `debian-apply`: an agent's process that is itself taken over could take the key from a reading
command and use it without a person's yes. What bounds it then is the account on the admin machine, so open there only what
you accept to lose.

`debian-run` runs a shell command with the rights of that account: the approval is the safeguard, and the account's
`sudo` rules are the limit. Keep them narrow. The simulation shows a real dry run only for apt, systemctl and
the talixio-cli commands above; for anything else the person approves on the command alone, and the agent says so.
