# Getting started: a master, the assistant, and Claude Code sessions

This walks through a first real setup, in order: where to put the master, how Talixio AI
Assistant reaches it, and how the `code` pack starts Claude Code sessions on a separate Docker.
Each step says how to check it before going on.

## The master is a Debian package (0.58.0)

On a Debian or Ubuntu machine, a new one or a master set up earlier by the scripts below:

```bash
curl -fsSL https://raw.githubusercontent.com/fredolier/talixio-ai-agent-network/main/scripts/setup/fleet-update.sh | sudo bash
```

It downloads the package `talixio-fleet` of the latest release, checks its checksum and installs it with apt. With the
file in hand, `sudo apt install ./talixio-fleet_<version>_amd64.deb` does the same. Then, for each new version:

- `sudo apt update && sudo apt upgrade` where the machine reads a package repository that has `talixio-fleet`;
- `sudo fleet-update` otherwise (`--check` only says whether there is a newer version);
- or without a terminal, once turned on (0.66.0, off by default): see below.

| What | How |
|---|---|
| Kept | configuration, keys, secrets, memory, missions, and the values you changed by hand on the Secrets page. The package holds none of them. |
| Done for you | the packs, the secrets confirmed for commands that changed (those that were in order before), the sessions' image when its version changed, `fleet-check` |
| If it fails | a step that stops, or a check that passed before and no longer does: everything is put back as it was, and apt reports a failure. `sudo dpkg --configure -a` tries again. |
| By hand | `sudo fleet-update --rollback` puts back the version before, with the master's memory as it was then (`--yes` when that copy is more than a day old) |
| While a mission runs | nothing starts, and apt says why. `sudo fleet-update --force` goes ahead and cuts it. |
| Removing | `apt remove` stops the service; `apt purge` also removes the programs. Memory, keys and settings are never deleted. |

The copy for going back is in `/root/fleet-setup/previous` (root only: it holds the master's keys) and does not include the
team's work folder. The log is `/root/fleet-setup/update.log`; closing the terminal does not stop an update.

### Updates without a terminal

Turned on once, as root on the master:

| Command | What it does |
|---|---|
| `sudo fleet-auto button` | looks for a new version every hour, or at once with **Check now**; installs it when **Update now** is pressed, on the master's own page (Settings, What's new), in the assistant (My agent team), or on `POST /api/update` |
| `sudo fleet-auto auto` | the same, and installs it by itself the night after announcing it, from 3 am on the master's clock, once no mission runs and no agent is at work |
| `sudo fleet-auto off` | neither, as after the installation |
| `sudo fleet-auto` | the mode, and how the last update went |

Only the latest published release can be installed, its checksum verified, with the same copy, checks and way back as
above. A version that failed, or that you went back from, waits for you to ask. Releases are not signed: the
notice of `auto` is there for you to see a version you did not publish, and to stop it (**Do not install it**, on the master's page
or in the assistant, or `POST /api/update/hold`). It is of at least eight hours: a version first seen after 7 pm waits for the night
after. For a longer one, put `FLEET_NOTICE_S=86400` (a day, in seconds) in `/root/fleet-setup/update.env`. A file replaced after the
announcement starts the wait again; a newer version does not: the one announced is still installed that night, unless you stop it,
delete its release or mark it as a pre-release. Where the repository is private, put
`TALIXIO_GITHUB_TOKEN=…` in `/root/fleet-setup/update.env` (root only). Log: `/root/fleet-setup/auto.log`.

### When another tool decides the version

A tool that keeps several machines at the versions it has written down (Talixio Debian, Ansible) asks for one version instead
of « the latest »; leave `fleet-auto` at `off` then, so that one of the two decides:

```bash
sudo fleet-update --to 0.72.0 --sha256 <the package's checksum> --when-idle
```

- `--to` installs that version and no other, with the copy, the checks and the way back described above. It never goes to an
  older version than the installed one: that is `--rollback`. With `--check`, it only says what would be done.
- `--sha256` refuses any other file, so the checksum the tool keeps counts, not the one GitHub gives.
- `--when-idle` also waits for the agents at work, not only for the missions.
- Exit code 0: that version is installed. 75: something is at work, nothing was changed, ask again later. Anything else: it
  failed, and the message says what is in place.

### The service is named talixio-fleet since 0.72.0

It was `talixio-agent`, the name of Talixio Backup's own agent, so the two could not be on the same machine. The update renames
it by itself. Commands change (`systemctl status talixio-fleet`, `journalctl -u talixio-fleet`), and lines logged before the
update stay under `journalctl -u talixio-agent`. Settings made with
`systemctl edit` follow. The account, the folders and the program keep their names. After
`fleet-update --rollback` the service keeps the new name. Do not install a package older than 0.72.0 over it with apt: it would
add a second service.

- Talixio Backup's agent on the same machine was hidden until then. `fleet-check` says so when it does not start with the
  machine: `sudo systemctl enable --now talixio-agent`.
- A power cut in the second between the two names can leave no master running: `sudo fleet-update --rollback --yes`.
- To remove the master, use `apt remove talixio-fleet`. After a rollback to a version before 0.72.0, that version's own
  `service uninstall` would stop Talixio Backup's agent instead.

## The quick path: four scripts

`scripts/setup/` does steps 1 to 5 below for a Debian or Ubuntu master and sessions' machine, and
checks the result. Each script is safe to run again.

| Where | Command | What it does |
|---|---|---|
| master (root) | `bash fleet-master.sh` | installs the package `talixio-fleet`, 0.72.0 or newer (`--from-source` builds the program from the branch instead), writes and checks a configuration, installs the service and the packs `code`, `assistant`, `watch`, `oversight`, `publish`, `infra`, `prospect`, `staffing`, makes the sessions' ssh key and the assistant's token, and prints what to copy |
| sessions' machine (root) | `bash fleet-sessions-host.sh '<key>'` | Docker, an account `fleet` that may use it, the master's key (`--from <address>` to accept it from one address only), ssh by key only, a first container; prints `CODE_SSH_HOST`, `CODE_SSH_HOSTKEY` and how many sessions fit |
| sessions' machine (root) | `bash fleet-measure.sh [minutes]` | while sessions work: what each weighs (CPU, memory) and the machine, every 10 s, then the `CODE_MAX_PARALLEL` it holds; reads only |
| sessions' machine (root) | `bash fleet-sessions-host.sh --revoke` | withdraws the master's key and stops the sessions running there (run the script again with a key to let it back) |
| master (root) | `bash fleet-secrets.sh` | reads `/root/fleet-setup/fleet.env` (model: `fleet.env.example`) and saves each secret on the master, tied to its command and role, through the API on the loopback (the code sessions, and when filled the library, infrastructure and publish packs) |
| master (root) | `bash fleet-check.sh` | checks the service, version, packs, the assistant's token, a connected model, the secrets, ssh and Docker on the sessions' machine (host key checked), the sessions' image, and for each GitHub project that the token reads and may push and that the main branch is protected; changes nothing |

What stays by hand: a model provider on the master's interface, the three values in the assistant,
the git token and branch protection on the forge, `claude setup-token`, and « run code-image ».

### All of it in one command (0.54.0)

From a Linux machine of yours that reaches the new VMs over ssh as root (the fleet's talixio-debian admin machine is a
good place), `fleet-install.sh` runs the scripts above on each machine, in order, and writes the master's `fleet.env`
from what they print:

```bash
curl -fsSLO https://raw.githubusercontent.com/fredolier/talixio-ai-agent-network/main/scripts/setup/fleet-install.sh
bash fleet-install.sh --master root@192.168.1.20 --sessions root@203.0.113.7 --from auto \
    --admin local --projects 'demo=https://github.com/me/demo'
```

- It copies `scripts/setup/` to each machine, gives your ssh key to a machine that only knows your password (the
  sessions' machine turns password logins off), and reuses one connection per machine.
- `--from auto` accepts the master's key on the sessions' machine from the master's public address only.
- `--jump root@<host>` reaches a master that has no public address (a VM behind its Proxmox host) with `ssh -J`. Nothing
  comes in to the master from outside: the assistant calls it on their shared private network (its certificate is
  pinned, so no reverse proxy may sit in between), the code sessions and the admin machine are reached by the master
  over ssh, outgoing. Open its web page from home through the same host:
  `ssh -N -J root@<host> -L 7700:<master>:7700 root@<master>`, then `https://localhost:7700`.
- `--sessions-jump root@<host>` does the same for a sessions' machine that the master cannot reach directly (a container
  on another Proxmox host's private bridge). The master then goes through that host too: `fleet-jump-host.sh` makes
  an account `fleet-jump` there with no shell and no password, whose key line only lets it open ssh to the sessions'
  machine (`restrict,port-forwarding,permitopen="<address>:22"`, and `from=` the master's address with `--from`).
  It never edits the ssh server's configuration: if that server admits only some users (`AllowUsers`, as
  talixio-debian's `pve-host` role does), it stops and says to add `fleet-jump` there (`security.ssh.allow_users` of
  the host's declaration). `CODE_SSH_HOST` and `CODE_SSH_HOSTKEY` then hold two entries, comma-separated: the
  sessions' machine, then the host to go through; both host keys are checked. `fleet-jump-host.sh --revoke` cuts it.
- Machines of its own for the team (pack `park`): `fleet-jump-host.sh` makes the two doors it goes through, under an
  account `fleet-park`; the steps are in the pack's guide (`talixio-agent pack show park --file guide.md`).
- `--admin local` (or `--admin root@host`) prepares the fleet's talixio-debian admin machine with
  `fleet-admin-host.sh` (below) and gives the master the `debian` pack's four settings; the master's key for it never
  leaves the master. `--admin-like <user>` names whose talixio-cli settings to copy there (local: you),
  `--admin-key <file>` reuses a key the machines already accept.
- The git token and the Claude Code token are asked for, hidden (or `FLEET_GIT_TOKEN`, `FLEET_CLAUDE_TOKEN`). They reach
  the master on ssh's standard input, never on a command line. Left empty, run the script again later with them.
- It ends with `fleet-secrets.sh`, `fleet-check.sh` and the three values for the assistant. Running it again is safe.

| Where | Command | What it does |
|---|---|---|
| admin machine (root) | `bash fleet-admin-host.sh '<key>' [--root <checkout>] [--like <user>] [--key <file>] [--from <address>]` | an account `fleet` that logs in by key only, a copy of talixio-cli's configuration and the known host keys of `<user>`, a key of its own to reach the machines (printed, to deploy) or `--key` to reuse one, sudo rules checked with `visudo` (apt-get, `systemctl restart`/`status`, talixio-cli; a shell or an editor is refused); prints `DEBIAN_SSH_HOST`, `DEBIAN_SSH_HOSTKEY`, `DEBIAN_ROOT` |
| admin machine (root) | `bash fleet-admin-host.sh --revoke` | the master's key no longer logs in, its connections are closed |

### From a private repository (0.55.0)

When the repository is private, anonymous downloads stop working. Create a fine-grained token on GitHub
(*Only select repositories*: this one; permission *Contents: Read*), then give it as `TALIXIO_GITHUB_TOKEN`:

```bash
read -r -s -p "GitHub read token: " TALIXIO_GITHUB_TOKEN; echo; export TALIXIO_GITHUB_TOKEN
curl -fsSL -H "Authorization: Bearer $TALIXIO_GITHUB_TOKEN" -H 'Accept: application/vnd.github.raw' -o fleet-install.sh \
    "https://api.github.com/repos/fredolier/talixio-ai-agent-network/contents/scripts/setup/fleet-install.sh?ref=main"
bash fleet-install.sh --master root@192.168.1.20 --sessions root@203.0.113.7 --from auto
```

- `install.sh`, `install.ps1`, `fleet-master.sh` and `fleet-install.sh` then read releases and scripts through GitHub's
  API. The token goes to api.github.com only (and to git over https for `--from-source`), never to the storage the API
  redirects a download to, and never on a command line of theirs; `fleet-install.sh` hands it to the master on ssh's
  standard input. (The `curl` above is yours: type it in a shell whose history you keep to yourself.)
- `TALIXIO_REPO=owner/name` names the repository, for a fork or after a rename. `FLEET_BRANCH=<branch>` reads the scripts
  (and builds, with `--from-source`) from another branch than `main`, the published one.
- This token only reads. The git token of the `code` pack (`CODE_GIT_TOKEN`) is another one, that writes branches.
- If a machine that holds it is lost, revoke the token on GitHub.

## 0. Choose the machines

| Role | What it needs | A good fit |
|---|---|---|
| **Master** | Always on, 1 to 2 GB of memory, reachable by the assistant | A small VM next to the assistant (same network), or the assistant's own host |
| **Docker for code sessions** | Docker, 4 GB of memory and 2 CPUs per session, **nothing else of value** | A separate VM or small machine: 8 GB runs 1 session, 16 GB runs 2 to 3 |
| **Assistant** | Already running | Unchanged |

The master never runs code sessions itself: it reaches the sessions' Docker over ssh. Keep the
sessions' Docker away from the master and the assistant: a session holds a Claude Code token and
has an open network.

## 1. Install the master

On the master's machine (Linux, as a service under a dedicated account):

```bash
curl -fsSL https://github.com/fredolier/talixio-ai-agent-network/releases/latest/download/install.sh | sh
curl -fsSLo talixio.toml https://raw.githubusercontent.com/fredolier/talixio-ai-agent-network/main/talixio.example.toml
# then edit talixio.toml: model, providers, capabilities
```

In `talixio.toml`, let the assistant reach the API: `listen = "0.0.0.0:7700"` (or the machine's
address on your network). Then:

```bash
sudo ~/.local/bin/talixio-agent service install --config talixio.toml
sudo talixio-agent pack install code
sudo talixio-agent pack install inventory   # optional: choose hosting from Talixio Inventory
sudo systemctl restart talixio-fleet
```

Check: `sudo systemctl status talixio-fleet` is active, and the log prints the certificate's
fingerprint.

## 2. Two values to copy from the master

```bash
sudo cat /var/lib/talixio/.talixio/tls-fingerprint
sudo -u talixio-agent /opt/talixio/talixio-agent token add assistant --scope approve --state-dir /var/lib/talixio/.talixio
```

- The **fingerprint** (64 hexadecimal digits) identifies the master's certificate.
- The **token** (`txa_…`) is shown once. Make it as the master's account (as above), so that the
  master can read the token file; it is read again without a restart. Its scope lets the assistant give missions, read them,
  read the spend and answer approvals; it can never change keys, models, secrets or tasks. Never
  give the assistant the master's own token (`api-token`).

## 3. Connect the assistant

In Talixio AI Assistant: **Settings → Connected accounts → My agent team**:

- **Agent team address**: `https://<master>:7700`
- **Agent team token**: the `txa_…` token
- **Master certificate fingerprint**: the 64 digits

Check: **To handle** shows a **My agent team** tab; ask the assistant *"what missions does my
agent team have?"*. If the master's certificate ever changes, the assistant sends nothing and
says so: copy the new fingerprint only if you know why it changed.

If the master is not on the assistant's network (a rented VM), reach it through a tunnel you run
(WireGuard, an ssh tunnel): the API must never be open to the internet.

### Claude as well (optional)

Claude can give missions to the same master and follow them, from Claude Desktop: see
[connectors/claude](../connectors/claude/README.md). It needs its own token, of scope `message`.

## 4. The Docker for code sessions

On that machine: install Docker, create an account allowed to use it, and give the master its ssh
key:

```bash
ssh-keygen -t ed25519 -f fleet-code -N ''         # on the master; fleet-code.pub goes to the account's authorized_keys
ssh-keyscan -t ed25519 <docker host>               # the host key, for CODE_SSH_HOSTKEY
```

On the git forge: protect the main branch of each project (no direct push, review required) and
make a token that can push branches only. On your own machine: `claude setup-token` for the
sessions' Claude Code token.

## 5. Secrets and settings of the `code` pack

On the master's interface, **Secrets**, for `code/code-start` (and the ssh ones for
`code-image`, `code-status`, `code-wait`, `code-result`):

| Name | Value |
|---|---|
| `CODE_SSH_KEY` | the private key `fleet-code`, base64 on one line |
| `CODE_SSH_HOST` | `account@docker-host` |
| `CODE_SSH_HOSTKEY` | the `ssh-ed25519 AAAA…` line from `ssh-keyscan` |
| `CODE_GIT_TOKEN` | the branch-only git token, or a list `github.com=<token>;gitlab.com=<token>;<project>=<token>` |
| `CODE_CLAUDE_TOKEN` | the `claude setup-token` token |
| `CODE_PROJECTS` | `demo=https://github.com/owner/demo;site=https://github.com/owner/site`; a project may add rules: `\|client` (a client's code: refused, unless `\|client=claude`), `\|europe` (never to Claude Code), `\|ask=N` (minutes a question waits for you), `\|max=N`, `\|live` (sessions you talk to from the Claude app), `\|companion` (some that stay open), `\|base=<branch>`, `\|pr=draft`, `\|gitlab` (see the code pack's guide) |
| `CODE_MAX_PARALLEL` | `2` (sessions at once on that Docker) |
| `CODE_MAX_MINUTES` | `120` |
| `CODE_BOARD_URL`, `CODE_BOARD_TOKEN` | optional: the assistant's address and a board token, so each session shows on the assistant's agent board and burndown, with what it cost (step 6) |
| `CODE_OPEN_PR` | optional: `draft` or `ready`, so each session opens its branch's pull request on GitHub after the push (the git token then needs "pull requests: write"). Merging stays yours |
| `CODE_EGRESS_HOSTS` | optional, recommended: the only hosts a session may reach, e.g. `registry.npmjs.org,.pypi.org,files.pythonhosted.org,index.crates.io,static.crates.io` (`api.anthropic.com` is always added). Without it, a session's network is open |

Give them to the role `code/lead`. Then ask the master once: *"run code-image"* (builds the
sessions' image on that Docker, a few minutes).

## 6. Sessions on the assistant's agent board (optional)

In the assistant, **Pilotage → Agents → Connect a machine**, name it `fleet`, and run the command
it gives on the master's machine. Then copy the board token it saved:

```bash
sed -n 's/^Authorization: Bearer //p' ~/.talixio/agent.auth
```

Set it as `CODE_BOARD_TOKEN`, with `CODE_BOARD_URL` = the assistant's https address. Each session
then shows on the board when it starts, with its brief, and when it ends, with its result and
the branch it pushed. The token stays in the session script's hands: Claude Code never sees it.

A session that needs a decision asks it there and waits, 30 minutes by default: answer it from the board (Pilotage → Agents)
and it goes on. Without an answer, it ends with its branch pushed. Details: the code pack's guide, "Answer a session".

### Sessions you can talk to (optional)

`sudo bash fleet-live-login.sh` on the sessions machine signs Claude Code in with your own subscription, once for every
project. With one more line in `CODE_PROJECTS`, `mine=https://github.com/<you>/*|companion|pr=draft`, you can then ask your
assistant for a session on any of your repositories, as many as you want, and talk to it in the Claude app. What it gives a
session, and its limits: the code pack's guide, "Talk to a session" and "Sessions that stay open".

## 7. A first trial

In the assistant: *"give my agent team the mission to add a CHANGELOG entry check to project
demo, in one Claude Code session; achieved when a branch fleet/… is pushed with a passing test."*
Approve. Follow it with *"where is the team's mission?"*, on the board, or on the master's
interface. Review the branch and merge it yourself.
