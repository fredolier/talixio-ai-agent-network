# Pack "park": machines of its own for the team

The team can ask for a machine, work on it over ssh and give it back, inside one closed area ("park") that talixio-debian
holds on a Proxmox host. A machine is an unprivileged Debian container with Docker, Compose and git: inside it the team
does what it likes, outside it nothing is open.

- `park-status [machine]`: the sizes offered, the limits, what is left, and each machine with its purpose and end date.
- `park-create <size> <hours> "<purpose>" [mission id]`: asks for a machine and waits until it is ready.
- `park-run <machine> "<command>"`: a shell command there, at most 25 minutes; its exit code and the end of its output.
- `park-put <machine> <file> <path>`: one file, 20 MB at most; a private key is refused.
- `park-extend <machine> <hours>`: a later end date, within the park's longest life.
- `park-remove <machine>`: gives the machine back. Refused for a machine a person keeps.
- Role `park/builder`: tries things on such machines, measures, reports, gives them back.

## Why nothing here waits for an approval

The limits are not in this pack, nor in an instruction to a model. talixio-debian holds them: the token opens one park
and no other route; sizes, number of machines, creations per day, lifetime and network are the operator's; a machine
past its end date stops, then is deleted. Opening the park, paying for a machine and publishing a site stay with the
person, who sees every machine in the console (Dashboard, Parks), and keeps it or deletes it there.

## Setting it up

1. In talixio-debian, declare the park and open it: `parks.<name>` in talixio-cli's configuration, then
   `talixio-cli park:init <name>` (shows), `--yes` (does). The README of talixio-cli, section "Parks", says it in full.
   Then `talixio-cli api token:create fleet park --machine --park <name>` prints the park's token, once.
2. On the master, a key made for this only:
   `ssh-keygen -t ed25519 -N '' -C fleet-park -f /root/fleet-setup/park`. Its public half goes in the park's
   declaration (`account.authorized_keys`), so that each new machine admits it, and to step 3.
3. The two doors, each an account with no shell that opens one address and nothing else
   (`scripts/setup/fleet-jump-host.sh`):
   - on the admin machine, to talixio-cli's API:
     `bash fleet-jump-host.sh '<public key>' --account fleet-park --to 127.0.0.1:8081`
   - on the Proxmox host, to the park's addresses:
     `bash fleet-jump-host.sh '<public key>' --account fleet-park --to 10.10.20.201 --to 10.10.20.202`
4. In `fleet.env`: `PARK_SSH_KEY` (`base64 -w0 /root/fleet-setup/park`), `PARK_TOKEN`, `PARK_API` and
   `PARK_API_HOSTKEY` (printed on the admin machine), `PARK_JUMP` and `PARK_JUMP_HOSTKEY` (printed on the Proxmox host;
   leave them empty when the master reaches the machines directly). Then `fleet-secrets.sh`, which gives the key and the
   token to the role `park/builder` alone.

One park per team: for a client, install the pack a second time under another name, with that park's token.

## Cutting it

- The token: `talixio-cli api token:revoke fleet` on the admin machine. Nothing can be asked for any more.
- The doors: `bash fleet-jump-host.sh --revoke --account fleet-park` on both machines. Open connections close.
- The machines: Parks in the console, or wait: each one stops at its end date.

## What an operator should know

- A machine reaches the internet. It can download anything, and send out whatever was put in it: that is why the role
  puts no secret and no client data there. It reaches no private network, and nobody reaches it from outside.
- What runs there has root through Docker, inside an unprivileged container that shares the Proxmox host's kernel. A hole in
  that kernel is the one way out this design does not close: keep the host up to date, and do not put the park on the
  host that carries your production.
- Every machine of a park accepts the same key: an agent of the role can reach a machine another mission asked for. The
  instructions forbid it; only a second park would prevent it.
