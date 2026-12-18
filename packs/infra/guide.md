# Pack "infra": the infrastructure pilot

Reads the fleet's machines from talixio-debian's collector (talixio-monit): their health, pending updates (security
first), failed services, whether they must reboot, their last backup, and their known vulnerabilities (CVEs, from the
Debian security tracker). **Read only**: no command of this pack changes a machine.

- `infra-state [machine]`: one line per machine, those needing attention first; with a machine, its detailed state.
- `infra-cve [machine]`: the CVEs, totals and per machine; with a machine, each one with its fixed version.
- Role `infra/watcher`: investigates an alert or checks the fleet each week, and ends its mission with lines
  `Proposed action: security-upgrade|upgrade|restart|reboot <machine> [unit]`.

## Setting it up

On the master, for `infra/infra-state` and `infra/infra-cve`: the secret `INFRA_MONIT_TOKEN` (a **read-only** token of
the collector, never talixio-cli's operator token) and the setting `INFRA_MONIT_URL` (`https://monit.example`, or
`http://127.0.0.1:<port>` when the collector runs on the master's machine). One collector per pair of settings: for a
second fleet (a client's), install the pack a second time under another name with its own token.

## Actions stay with the person

The pack has no command that acts. The assistant (Talixio AI assistant 1.208.0 and later) gives the team a mission for
`infra/watcher` when a machine turns CRITICAL, reads the `Proposed action:` lines of its result, and offers each one to
the person: « prépare l'action 1 » simulates it on the machines with talixio-cli (`infra_plan`), and carrying it out
always asks the person (`infra_execute`). talixio-cli's operator token never reaches the team.
