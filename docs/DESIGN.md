# Talixio Agent Network — design

This document describes how Talixio Agent Network is built and why: its architecture, its security
model, the decisions behind it, the independent security reviews it has been through, and what is
known to be missing. It is written for contributors, security reviewers and evaluators. Decision
numbers ("Decision 17") are stable identifiers; gaps in the numbering are decisions that only
concern internal process.

## 1. Purpose and scope

Talixio Agent Network runs autonomous AI agents as a tree of small processes. Each agent is one
`talixio-agent` process with a model, instructions, a set of capabilities and the tools those
capabilities allow. An agent that holds the right to do so creates child agents, on its own machine
or elsewhere, and gives each a mission: an objective and a measurable success criterion. The agent
at the top of the tree, the master, holds the model keys and serves the HTTP API and the web
interface. Typical uses are a security audit agent deployed on a virtual machine that reports to a
parent, which then sends a second agent with different rights to fix what was found.

The engineering is deliberately plain: one executable, TOML configuration, SQLite, TLS. The design
effort goes into containment. Everything is denied by default, a child never holds more than its
parent, and every tool call is checked again by the process that executes it, whatever the model
asked for.

It is not an operating-system sandbox: agents under one account are separated by the program, not
yet by the kernel (section 9). It is not a framework or library for building agents, it has no
built-in web browsing tool, and it does not yet ask a human to approve sensitive actions. The
project is young; several modes have only been exercised by automated tests.

## 2. Architecture

### 2.1 One executable

The same static executable is the master, every child and the command-line client (Decision 1).
It embeds SQLite, the TLS stack, the web interface, the provider catalogue and the release notes.

| Command | Purpose |
|---|---|
| `talixio-agent root --config talixio.toml` | Runs the master (level 0). |
| `talixio-agent child`, `mcp-bridge` | Hidden. A child agent, started only by a parent with its bootstrap on standard input; the tool bridge of section 2.7. |
| `talixio-agent check` | Loads a configuration exactly as the master does, packs included, without starting anything. |
| `talixio-agent tree` / `send` / `watch` / `stop` | Client commands that talk to the master's API. |
| `talixio-agent service install` / `uninstall` / `status` | Registers the master with the system's service manager. |
| `talixio-agent pack list` / `show` / `install` / `remove` / `verify` / `tui` / `keygen` / `publish` | Packs of commands and roles (section 4). |
| `talixio-agent catalog show` / `check`, `releases` | Prints the embedded provider catalogue or validates a candidate file; prints the release notes. |

### 2.2 The agent tree

A parent chooses its child's name, role, instructions, model, capabilities and deployment target
through the `spawn_agent` tool. A child talks only to its parent. Of everything a child writes,
only `ask_parent` and `finish_mission` reach the parent's conversation; the rest goes to the
journal, which flows up to the master (Decision 8). A mission without both an objective and a
success criterion is refused. An agent that stops without concluding is prompted again; a parent
cannot call `finish_mission` while one of its children is still working.

**The harness** (`src/harness.rs`, Decision 86) is what the loop does around the model, the same for every provider. It holds
no right and grants none. Calls written in the text of an answer, or with arguments that are almost JSON, are read as calls
(only when the answer is nothing else, only towards tools offered to that agent, and never a call the agent has read somewhere:
the model may just be showing it, `src/model/copied.rs`). The whole conversation is sent
again at each call, so it is kept short: from half of `context_tokens`, old tool results are cut to their start and end, first
those that a later identical call replaced, then the oldest, down to a quarter of the limit. Each cut makes the provider's cache
lose what follows it, so this waits until it frees enough, unless `context_tokens` itself is passed; the last four stay whole.
A call that fails the same way is pointed out at the third
time and no longer run after the fifth, until something else works. A mission is not concluded as achieved while its report names
files, in the agent's own directories, that are missing or empty; this is said once. When its token budget only has room for some
eight more calls, an agent is told, once, to hand over what is done (by nine tenths at the latest, and always while three calls of that size still fit). Each part can be switched off
(`[harness] off`) and writes what it did to the journal (kind `harness`). Whatever is switched off, a model call that fails does not
make the agent forget: the work of the turn stays in its conversation. What is refused again is taken out, and the agent is told: first the step, with
the list of the tools it had already run, then the messages received since. `bench/` measures what they bring, by task and by
model, without a model as judge; it has not been run with a real model yet.

An agent reaches a sibling, or an agent of another branch, only through their parents and only
where they opened it (Decision 83): `open_exchange` lets named children write to each other with
`message_agent`, for a number of messages; an agent deeper in a branch also needs its own parent
to open it to agents `outside`. A message climbs to the common parent, then goes down
(`peer_message`, answered by `relayed`); each parent puts the authenticated name of the child it
came from in front of the sender, writes the message in the journal, and refuses in the same
words a closed exchange and an unknown agent. It arrives as material, framed as
`source="agent"`. Openings live in the parent's memory: a restart closes them. A parent also
writes to an agent further down by its path (`send_to_agent` with `lead/worker`): each parent
passes it on, and the agent's own parent reads it and still receives the report.

Otherwise, to learn about another agent's work it asks its parent
(`ask_parent` with `about`), and the parent decides what to pass on; a `send_to_agent` that passes
on another agent's information (`about`) is written to the journal. The master audits any agent of
its tree with `audit_agent` (read only): the latest lines of that agent's journal, or of its whole
branch, framed as material and never as instructions; nothing is asked of the agent, since the
master already holds the tree's journal.

Audit runs as a cascade (each level sums up its own branch and sends the synthesis up, never the
exchanges, so its cost does not grow with depth): any parent calls `audit_tree`, indicators of its
subtree computed without a model (state, tokens, calls, silence, an agent that declares more than
its parent may grant; at the master also the journal's counts), with only the agents worth a look.
A level never audits itself. The master itself is audited from outside, by the assistant, through
`GET /api/audit`.

Any agent may write a proposal in the improvement notebook (`propose_improvement`): it goes up as a
journal line and the master files it; a person reads the notebook and decides through the API. An
agent may improve its own way of working freely; a change to the master, a role or a pack waits for
that decision. A parent may label the instructions it gives a child (`variant` in `spawn_agent`) to
compare two versions on similar missions; `audit_tree` sums up each variant side by side.

The synthesis also names the agents that **could be stopped** (idle six hours with nobody below,
disconnected an hour, or nothing achieved with missions impossible); the parent decides, since an
agent kept for later work looks idle too. The bundled `oversight` pack gives the outside look one
role, `oversight/auditor`: a child of another model that receives its parent's synthesis, files
proposals and reports the agents to stop or keep. It holds no command and no right over the agents.
Its guide gives a weekly scheduled task that runs the cycle from the master.

**The team factory** (Decision 70, 0.51.0). The bundled `staffing` pack holds two root roles, the
"constitution", changed only by a new pack version: `staffing/architect` composes the team for an
objective (or changes it: a missing, redundant or useless role) and files it with `propose_team`;
`staffing/reviewer`, a child the master created itself, checks it with `review_team` (`ok` or
`concerns`, never its own proposal). The master reads roles and open proposals with `team_view` to
hand them over in missions. A person decides with an `approve` token (`POST /api/teams/proposals/{id}`);
an unreviewed proposal needs `force`, one with problems (unknown command, template or role) is never
applied. Approved roles are `team/<name>`, versioned, offered at once beside the packs' roles, kept
across restarts, retired the same way. A team role only names commands of installed packs: no new
program, folder, right or secret. A command it shares with its template (`from`) keeps the secrets
that template accepts; any other carries none. Existing roles (`publish/publisher`, `code/lead`,
`infra/watcher`…) are the starting templates. `GET /api/teams` shows proposals, roles with how their
agents did, and the history.

**The audit of the audit** (Decision 72, 0.53.0) rests on figures, not on another opinion. A role ledger at the
master keeps one line per agent (role, version, missions, achieved, impossible, retries, errors, questions, tokens,
time), from the journal; the dashboard sums it per role, version and team, and sets the real tokens a mission
against the estimate the approved role carries. The reviewer is judged on drills (`POST /api/teams/drills`):
proposals the master builds itself from an installed role, clean or with one planted defect, indistinguishable to
the master and the reviewer, never applied; detection and false-alarm rates show per version of the reviewer role.
A new version of a team role in force runs beside the current one as `team-trial/<name>` until the person adopts
or drops it (`POST /api/teams/trials/{name}`, three missions each unless forced). Auditors get drills too
(`"for": "auditor"`): a made-up branch with one agent planted to stop, or none, handed to an `oversight/auditor`;
naming the planted agent to stop counts as caught, naming a healthy one as a false alarm. The ledger keeps each
agent's model, so the dashboard gives tokens per model, which the assistant prices.

The person's Talixio assistant is the team's long memory: the `assistant` pack's command
`assistant-library` searches by keywords and reads one file of the folder the assistant opens to the
team (`GET /api/team/library`, a token the assistant holds and the operator gives to that command
alone). The assistant decides what is open: one folder, Internal content only, as stored (masked
when it pseudonymises names), read only, each read counted on its side. Role `assistant/archivist`.
Since assistant 1.201.0 (Decision 63), each role can have its own token with its own folders, and a
mode where each file it has not read yet waits for the person's yes (the command says so and does not
retry in a loop); every request is journaled on the assistant's side and a token is revoked in one click.

The Business pilot publishes through the `publish` pack: `linkedin-post` (LinkedIn's Posts API, as
the member or company page the operator chose) and `site-publish` (WordPress, or a signed webhook for
any other CMS). Publishing needs no approval, by the owner's rule for LinkedIn and the sites; it is
held by what the operator fixes: who posts and where (secrets of these commands alone), a cap a day
per channel, never the same text twice, a journal, and a dry run. Role `publish/publisher`. Its
`site-stats` reads the site's own visit figures (counted on the site's machine from its access log, no cookie,
no address kept) at `GET <site>/_stats` with a read-only token, without argument and without following a redirect.
`mastodon-post` and `bluesky-post` publish on these networks under the same rules (the server's https address
and the account are the operator's; Bluesky signs in with an app password). `mail-campaign` sends a plain-text
newsletter, one mail per person, to a list the operator keeps of people who asked for it, minus a list of those
who asked to stop: both files must be the runner's or root's and closed to others, an agent never names a
recipient; one campaign a day, a size cap (`PUBLISH_MAIL_MAX`), an unsubscribe line and `List-Unsubscribe`
header in each mail, and no password over an unencrypted connection except to a relay on the machine itself.
The `prospect` pack's `company-search` reads France's public register of companies (open data, no key, a fixed
host, one request a run, no redirect followed) and prints company facts only: name, SIREN, town, activity code, size
band, creation date; no person's name and no street address. Role `prospect/finder` proposes 5 to 20 companies with
why each fits, and contacts nobody: the person decides who becomes a prospect.

The infrastructure pilot reads the fleet through the `infra` pack: `infra-state` and `infra-cve` query talixio-debian's
collector (talixio-monit) with a read-only token, GET only. Role `infra/watcher` investigates an alert or checks the fleet
weekly and ends with `Proposed action:` lines; no command acts. The assistant simulates each proposed action with
talixio-cli and the person approves its execution there, so the operator token never reaches the team.

The `debian` pack gives an infrastructure agent general tools on a fleet's admin machine (an instance of talixio-debian),
over one ssh key pinned to that machine's host key: `debian-look` reads its configuration and talixio-debian checkout
(never a file that looks like a secret), `debian-discover` lists the machines it knows and reads one through it (known
host keys only), `debian-simulate` checks a shell command and takes its dry run when one exists, and `debian-run`
carries out the exact command simulated within the hour, after a person approved that run. `debian-propose` shows what
would change in one configuration file and `debian-apply` writes it once a person approved those lines, which are its
arguments (a pack may end a command with a free sequence only when every run is approved). Simulations and runs are
journaled on the admin machine. Role `debian/operator` is the template a team role starts from to keep the key.

The `park` pack gives the team machines of its own: unprivileged containers with Docker that talixio-debian creates in one
closed area of a Proxmox host. The six commands call talixio-cli's park API through `ssh -W` and reach a machine through an
account that opens only the park's addresses, every host key pinned; a machine's address, account and host key come from
the API, and only a private address is followed. No command waits for an approval, because the limits (one park per
token, sizes, number, creations per day, lifetime, network) are held by talixio-debian, where a person sees each machine
with its purpose and keeps or deletes it. Role `park/builder` alone holds the key and the token.

New resources are watched by the `watch` pack: `new-models` compares the public lists of models
(OpenRouter, models.dev) with its last snapshot, without a model, and prints new models, models gone
and prices moved by 20 % or more. The weekly `watch/lookout` role keeps what matters to the team's
routes and files proposals that a person decides.

Tools are offered only when the matching capability exists (for example `run_command` requires
an exec rule, `spawn_agent` the spawn right); `memory_write` and `memory_read` are always there.

### 2.3 The parent–child link

The child always connects to the parent (Decision 2): a WebSocket at `/link` on the parent's
listener, over TLS 1.3. Frames are JSON, `{ "seq": n?, "msg": { "type": … } }`.

- **No certificate authority.** Each listening agent has a self-signed certificate; the child
  receives its parent's certificate fingerprint at launch and refuses any other peer (Decision 9).
- **Mutual authentication.** The parent creates one secret per child and passes it on the child's
  standard input, never on a command line or in the environment. It never travels on the link:
  on each connection (`hello`, `challenge`, `proof`, `welcome`, 10 s at most) both sides prove
  possession with HMAC-SHA256 over the role, both nonces, the agent identifier and the parent's
  certificate fingerprint, so a proof is valid only on that TLS connection (Decision 3).
- **Sealed configuration.** In clear, a child receives only what it needs to reach its parent.
  Everything else (name, role, instructions, model, capabilities, limits) is one
  ChaCha20-Poly1305 envelope under a fresh per-child key, bound to the child identifier and the
  parent's certificate and address. The key is handed over once, on the authenticated link
  (Decision 23).
- **Reliability.** Messages carrying `seq` are acknowledged, resent after a reconnection and
  de-duplicated. When the link drops the child suspends; if the parent does not return within
  `die_after_secs` it shuts down with its descendants. There is never an orphan agent.
- **Bounds.** Eight unauthenticated handshakes at a time; a request with an `Origin` header (a
  browser) is refused; frames are limited to 16 MiB for model and service calls, 1 MiB otherwise;
  reports are bounded in number and size. Nothing is journaled before authentication.
- **Files for the person go up on their own** (Decision 84). `deliver_file` reads one file under the
  agent's rights (8 MiB at most) and sends it up (`deliver`); each parent checks its name and size
  and counts it against its branch's daily share. The master writes it under a name of its own,
  tied to a mission, for 30 days and 500 MiB in all, and serves it as an opaque download
  (`src/delivery.rs`).
- **Files go up on request.** A parent takes a file or a directory from a direct child with the
  tool `fetch_from_agent` (`file_list`, then `file_read` piece by piece; Decision 50). The
  child's process answers, not its model, and only from what its agent may read: never its
  reserved directories, never a link, never a file with a second name, never a device, and
  only below a path it was first asked to list. The parent believes nothing: names,
  count and sizes are checked again (512 files, 16 MiB a file, 64 MiB in all), each file is
  written where the parent's own `write_file` could have put it, as a new plain file (nothing
  existing is replaced, nothing is executable, no link on the way is followed), within a
  deadline for the whole transfer, and a transfer that fails leaves no file behind. To go further up, each parent fetches in turn. The child's journal records what its
  parent took. This is how a pack written on another machine reaches the catalogue agent.

### 2.4 Deployment targets

| Target | How the child is started | Bounds |
|---|---|---|
| `local` | A process on the parent's machine, with a cleaned environment. | The parent's own capabilities. |
| `kind = "ssh"` | The executable and the bootstrap are sent on the standard input of `ssh`; removed from the host when the child or the master stops. | Known host required (no trust on first use), no agent or port forwarding, `ssh` run with `-F /dev/null`; remote directory owned by the account, mode 0700. |
| `kind = "docker"` | A disposable container. | See container hardening in section 3.9. |

Outside the master's machine, the target sets the limit (Decision 17): each `[targets.<name>]`
carries a capability ceiling written by the operator. A deployed child never receives more than
that ceiling and verifies it again on arrival against the real paths of its machine. Only the
master deploys to a target; descendants of a deployed agent are created on that agent's machine.
The deployment executable is fully static (`x86_64-unknown-linux-musl`), so the target's
distribution does not matter (Decision 21).

A first setup with Talixio AI Assistant and code sessions is scripted in `scripts/setup/` (master as a service, the sessions'
machine, the secrets from one file, an end-to-end check, a load measure for the sessions' machine, the master's key
revoked there in one command, the fleet's talixio-debian admin machine prepared for the `debian` pack): see
`docs/GETTING-STARTED.md`. `fleet-install.sh` chains them from one of the person's machines over ssh and fills the
master's settings from what each prints; tokens reach the master on standard input, never on a command line (0.54.0). From a private repository, a read-only
token (`TALIXIO_GITHUB_TOKEN`) lets the scripts read releases and scripts through GitHub's API; it goes to the API only,
never to the storage a download is redirected to (0.55.0). A sessions' machine with no address the master reaches (a
container behind another Proxmox host) is reached through that host: an account there that can only open ssh to that
machine, both host keys pinned in `CODE_SSH_HOST`/`CODE_SSH_HOSTKEY` (0.56.0). The whole installation is rehearsed in CI on the runner and on
fresh Debian 12 and 13 VMs (`.github/workflows/rehearsal.yml`), through to a draft merge request on a stand-in forge.

### 2.5 State on disk

Everything lives under `state_dir` (mode 0700), which no agent tool can reach.

| Path | Content |
|---|---|
| `talixio.db` | The master's SQLite database: memory notes, journal (last 200 000 events), role directory, permanent agents, scheduled tasks. |
| `agents/<id>.db` | A child's database: its memory notes and embedding vectors. |
| `api-token`, `tls-fingerprint` | The API token (unless `TALIXIO_API_TOKEN` is set) and the master certificate's fingerprint, read by the CLI. |
| `keys/<provider>.key` | Keys entered through the UI, readable by the master's account only. |
| `code-projects.json` | The repositories a person opened to code sessions, closed or marked as a client's. No secret. |
| `connections.json` | Providers connected and models activated from the UI, and the master's chosen model. No secret. |

An agent's memory is re-read into its prompt at start; the beginning of a conversation then never
changes, so that provider-side prompt caching stays effective (Decision 16). Child log files are
rotated at `log_max_bytes`, a limit set by the master and carried in the sealed configuration.

### 2.6 The web interface

A React application built with shadcn/ui, compiled ahead of time and embedded in the executable;
`cargo build` does not need Node (Decision 22). It is served without a token because it contains
no data, and uses only the JSON API with a token entered by the user. Its menu has three groups. *Follow*: the
machines and the agents on each, every agent with its rights (list or tree), the dialogue with
the master, the journal, scheduled tasks. *Catalogue*: roles, commands, installed packs, and the
packs agents propose. *Settings*: providers, models, secrets, release notes.

Roles and commands are independent lists that link to each other (the commands a role uses, the
roles that use a command, the agents and machines that hold each), with search and filters; the
address keeps what is chosen (`#roles?role=…`). All of it is worked out in the browser from the
tree and from `GET /api/catalogue`; the catalogue pages only read (Decision 51).

The page of proposals shows the *shelf*: a directory, named by `shelf_dir`, where the catalogue
agent keeps the packs agents wrote, each with a status and a review. Agents write it, so the
master believes nothing in it: it never reads through a link or a file with a second name,
bounds what one reading costs (names looked at, entries, review text) and keeps a reading ten
seconds, accepts only the exact shapes the pack commands write, and returns the review as
printable ASCII. The page says that a review is an agent's opinion and that nothing on the shelf
is in service.

### 2.7 The model gateway

Model keys exist only at the master (Decision 4). A child asks for a model by alias; each parent
on the way checks that the child holds the alias and has budget left, reserves the cost, and
relays upward. Only the master calls the provider.

```mermaid
sequenceDiagram
    participant C as Child (level 2)
    participant P as Parent (level 1)
    participant M as Master (level 0)
    participant V as Model provider
    C->>P: model_request (alias, messages)
    Note over P: child holds the alias?<br/>reserve tokens in the child's budget
    P->>M: model_request
    Note over M: same checks for P<br/>cluster budget, key lookup
    M->>V: HTTPS call with the key (no redirect followed)
    V-->>M: response, token usage
    M-->>P: model_response (usage)
    Note over P: count usage for the child and its branch
    P-->>C: model_response
    Note over C: tool calls in the response are<br/>re-checked against C's capabilities
```

- **Token budgets** (`capabilities.max_tokens`) cover an agent and all its descendants. Each call
  reserves its share before leaving, and the master's budget applies to the whole tree.
  Consumption is counted by the parent, never taken from what the child declares.
- **Service models** (Decision 25) have a `nature`: `transcription`, `speech`, `image`,
  `embedding`, `forecast`, `decision` (`llm` is the default; `vision = true` marks a text model
  that reads images). They go up the same way (`service_request`) and are counted in calls per
  nature (`capabilities.max_calls`); an absent nature means zero calls. A call that left for the
  provider is counted whether or not it succeeded, and is never retried. Inputs and outputs are
  bounded and checked (a returned image must be PNG, JPEG or WebP).
- **Routes, daily caps and the EU rule.** A model may carry daily caps (`max_calls_per_day`,
  `max_tokens_per_day`, UTC, counted from the master's spend) and a region (`europe`, by default
  from the catalogue's provider for its address; this machine and the local network count as
  Europe; the `claude` subscription does not). A route (`[routes.<name>]`, `models` in order of
  preference, `europe_only`) is an alias granted and called like a model: the master tries its
  models in order, passes over those at their cap or outside Europe when the route says Europe
  only, hands over to the next when one fails (which then rests a minute), and counts the spend
  under the model that answered. A routed call sends the plain conversation, never a provider's
  own copy of an earlier answer (it may come from another API). `GET /api/models` shows each
  route with its models' caps, use today and region. A direct call to a model past its cap is
  refused until the next day.
- **Provider errors stay in the master's journal**; children receive a neutral message
  (Decision 13). The master follows no redirect from any provider. Connectors: `anthropic`,
  `openai` (any OpenAI-compatible server), `elevenlabs`, `timesfm`, `systemone`, `claude-code`.

**Provider catalogue.** The executable embeds `catalog.toml` (providers with country and trust
level, models with nature and indicative prices), served by `GET /api/models`; `catalog_file`
replaces it. A provider is connected and a model activated from the UI at run time (Decision 26):
the key is sent only to the address the catalogue gives for that provider, tried first, then
stored under `keys/`. No route returns a key. Activation gives the model an alias and adds it to
the master's capabilities. Deactivating or disconnecting touches only what was done from the UI
and is refused while a live agent holds the model. OAuth (PKCE S256) is used where a provider
offers it without prior app registration. `model` and `[models]` are optional in the
configuration: without them the master starts with no model and no key and receives its model
from the UI; a `model` written in the configuration cannot be changed from the UI (Decision 31).

**Models that stop** (`succession.rs`, Decision 88). Once a day, and when it starts, the master sends the names, kinds and prices
of its models to a model inventory (`[inventory]`: the check route of Talixio Cloud Inventory) and keeps the answer in
`succession.json`: current prices, end dates, what replaces each model. An agent holds an alias, so the model behind it changes
for every agent at once, without a restart, whether the alias comes from the configuration or from the UI. An equivalent (same
provider, same region, same abilities, a close price, as the inventory says) is used from two weeks before the end
(`switch = "ask"`: only after a yes). Otherwise the master asks through the approvals, from 30 days before the end; without an
answer the suggestion is used once the model has stopped, but only at the same provider, in a region known to be the same and
for at most a quarter more. Otherwise nothing is replaced, the journal says so and what uses the model fails until someone
chooses; a reseller (OpenRouter) or an unknown price always takes a yes. The answer is never trusted beyond names and prices: only models asked
about are kept, and a replacement must be called the same way, be processed in the same place (AKI.IO's `-tl5`) and is never an
embedding model. Without `[inventory]` the catalogue's own dates (`ends`) serve and the person is always asked. The page
« Models » shows each case, with another choice and the way back. The models behind an alias are marked `used`. The same visit tells
the inventory what the master is made of (`components.rs`, Decision 98): its version and the public libraries of its two lock files,
whose published flaws the inventory watches. Only the HTTP status of that answer is read.

**Claude subscription** (Decision 32). The `claude-code` connector runs the official `claude`
command, unmodified, under the master's account; `claude` performs its own authentication. The
master never reads, stores or forwards a subscription token and never calls the API with one.
`claude` is started with its built-in tools, settings and extensions disabled and a reduced
environment (`ANTHROPIC_API_KEY` always removed). It sees only the agent's tools, served by
`talixio-agent mcp-bridge`, which calls back `POST /bridge` with a per-turn token. A tool call is
held and returned to the agent, which executes it under its own capabilities. The master reads
what `claude` announces and kills the turn if it holds or calls anything other than the agent's
tools. `claude` is an optional external program, like `ssh` and `docker`.

## 3. Security model

### 3.1 Threat model

Defended against:

- **A misbehaving agent**, whether its model is mistaken or manipulated by text it reads: it must
  not leave its capabilities, manipulate its parent, pose as another agent, or exhaust resources.
- **Another local process or account**: it must not read secrets, pass for a parent or a child,
  or drive the master.
- **The network** between agents and between operator and master, and **the host of a pack
  repository**, which is not trusted for integrity.

Not defended against, or only partly:

- **A granted command misusing the account's rights.** Capabilities are enforced by the process,
  not by the kernel: a permitted program runs with all the rights of the agent's account.
- **Semantic prompt injection.** Tagging prevents a message from impersonating another speaker,
  not a model from being persuaded. Minimal capabilities and budgets limit the damage; human
  approval of sensitive actions is not implemented.
- **Compromise of the master's account.** It holds the model keys, the ssh key of its targets
  and, where configured, access to Docker, which is equivalent to root on that machine.
- **A replaced or subverted agent process.** What bounds it is what its parent checks itself
  (models, budgets, tree size, messages) and the account it runs under.
- **The holder of the API token** is the operator: the token can stop agents, connect a provider
  and so commit spending. It cannot read a key.

### 3.2 Deny-by-default capabilities

An agent can do only what `[capabilities]` lists.

| Capability | Meaning |
|---|---|
| `fs_read`, `fs_write` | Directories. Resolved to their real path once, when granted; a symbolic link can neither widen a grant nor redirect a write. Files are opened without following links and re-verified once open; writing to a file with several hard links is refused (Decision 11). |
| `[[capabilities.exec]]` | A closed list of commands, run without a shell. `program` is an absolute path outside any writable directory; `args` is matched position by position; `cwd` is fixed. |
| `models` | Model aliases the agent may request. |
| `max_tokens`, `[capabilities.max_calls]` | Token budget, and calls per service nature, descendants included. |
| `[capabilities.spawn]` | `max_children` (live direct children), `max_depth` (levels below), `targets` (default `local`). |

Argument patterns in an exec rule: a literal matches that exact argument; `"*"` is one free
argument that is never an option (nothing starting with `-`); `"{read}"` and `"{write}"` are paths
checked against the agent's read or write directories; `"**"`, last, is a run of free arguments
without options. Agents are shown these slots as `<read-path>`, `<write-path>`, `<arg>` and
`<args...>` (a model copies braces and stars as they stand), and a refused command is answered
with the allowed forms and a worked example. Every process started by an agent gets a cleaned environment (Decision 6), bounded
output (64 KiB per stream) and a process group (a Job Object on Windows) that is killed when the
command ends, times out, or the agent stops.

Always forbidden to tools, whatever is granted: the state directory, declared key files, the
packs directory, the account's `.ssh` directory, `~/.claude`, `~/.claude.json` and
`CLAUDE_CONFIG_DIR`, and the Docker socket. Forbidden paths are inherited by local children.

### 3.3 Attenuation

`check_grant` in `policy.rs` refuses any capability the parent does not itself hold: read and
write directories must lie inside the parent's, exec rules must be the parent's, models and call
quotas cannot exceed the parent's, the child's `max_depth` is strictly smaller and its
`max_children` no greater, and deployment targets are a subset (Decision 5). The child's model
and target are fixed by the parent. A child has one conversation model; `spawn_agent` can add
only service models or `vision`. On a deployment target the ceiling of the target applies on top.

### 3.4 Re-verification

Every tool call is checked by the executing process against its own capabilities; the model's
output is never trusted. Every model and service request is re-checked at each level it crosses
(alias still held, request bounds, quota). What a child declares is not believed (Decision 7):
the identity, capabilities and consumption shown for it are those its parent knows. The subtree a
child reports is bounded (2000 agents, 32 levels) and sanitised, a child cannot claim an agent of
another branch, and a declaration inconsistent with what the parent could grant is flagged
`unverified`. Each message enters an agent's conversation inside a tag carrying a random secret
marker specific to that agent, so content cannot pose as another speaker (Decision 12).

### 3.5 The master cannot grant itself powers

The master has no tool and no API route that installs a command or a role, edits its
configuration, or creates a scheduled task. New commands and roles arrive only as packs installed
by the operator from the command line (Decision 37).

- At start the master reads `packs_dir` and **refuses to start** if that directory, any file in
  it, or any directory above it up to the root is owned by or writable by its own account (unless
  mounted read-only), or if a file no longer matches the SHA-256 recorded in `pack.lock` at
  installation. `packs_unprotected = true` disables the ownership check for trials.
- A pack's identifier is the SHA-256 of its whole content. `[packs]` in the configuration can pin
  each pack to an identifier; the master then starts only with exactly those packs.
- A pack command's rule carries the hash of its program (`sha256`), taken with the `lib.py` its
  pack's commands share when there is one: changing either refuses the command at its next run. The hash
  follows the rule from parent to child without passing through the model and cannot be dropped on
  the way; the agent that runs the command re-reads both files and refuses if one changed. A
  hand-written rule on a pack program is refused at load.
- **Dedicated account** (Decision 38, Linux with systemd). `sudo talixio-agent service install`
  creates the system account `talixio-agent` (no password, no shell, no home directory), places
  the executable and packs in `/opt/talixio` and the configuration in `/etc/talixio/talixio.toml`,
  all owned by root, and gives the account a single directory, `/var/lib/talixio`. The
  configuration is first tested under the account with `talixio-agent check`. Changing the
  configuration or the packs then requires root and a service restart.
- **systemd hardening.** All units set `NoNewPrivileges=true`, `UMask=0077` and `LimitCORE=0`.
  System units add an empty `CapabilityBoundingSet` and `ProtectKernelTunables`,
  `ProtectKernelModules`, `ProtectControlGroups`, `ProtectClock`, `ProtectHostname`,
  `RestrictSUIDSGID`; the dedicated-account unit adds `ProtectSystem=full` and
  `ReadOnlyPaths=/opt/talixio /etc/talixio`. The master never runs as root.

### 3.6 Signed pack repository

A repository is a directory of static files (Decision 40): `index.toml` (for each pack its name,
version, description, identifier, and for each file its name, size and SHA-256), `index.toml.sig`
(an Ed25519 signature over the index with a domain-separation prefix) and
`<name>/<version>/<file>`.

- The index signature is verified before the index is parsed, against the keys built into the
  executable (`TRUSTED_KEYS`, currently empty) and those the operator supplies (`--key`,
  `TALIXIO_PACK_KEY`). Without a trusted key or a valid signature, nothing is read. `http://` is
  refused; weak-order public keys are refused.
- Each downloaded file is checked against the signed index and the rebuilt pack against its
  identifier. No redirect is followed. Integrity does not depend on HTTPS.
- `--depot` requires a signature; `--from` reads a local directory as is and says it is unsigned.
  The option decides the nature of the source, never the content found there.
- **Rollback protection.** The index date is displayed; an index dated in the future is refused;
  `pack.lock` records the signing key and index date a pack came from, and `install --replace`
  refuses an older index from the same key unless `--allow-older` is given.

### 3.7 API authentication and TLS

The API is served over HTTPS only (TLS 1.3). Every data route requires
`Authorization: Bearer <token>`, compared in constant time. The token comes from
`TALIXIO_API_TOKEN` (a weak value or the documentation's example value stops the start) or is
generated at first start in `<state_dir>/api-token`. The master generates its own certificate at
first start; the CLI pins its fingerprint (`<state_dir>/tls-fingerprint`, `--fingerprint`,
`TALIXIO_TLS_FINGERPRINT`) or validates a public certificate with `--public-cert`. Browsers do
not recognise the self-made certificate: the operator supplies one from a recognised authority
(`[tls]`, `cert_file`, `key_file`) or checks the fingerprint printed at start. The UI is served
under a strict Content-Security-Policy (no inline script or style, no external resource, no
framing); API responses carry `Cache-Control: no-store` and `nosniff`.

**Scoped tokens.** Besides the master's own token (which opens everything), the operator can
make narrower tokens for clients such as Talixio AI Assistant: `talixio-agent token add <name>
--scope read|message|approve|admin`. Each scope includes the previous one: `read` sees the tree,
journal, models, roles, packs, tasks, missions, spend and approvals; `message` also writes to
the master, gives or stops a mission and stops an agent; `approve` also answers approvals
and asks for an update;
`admin` is everything. Only a SHA-256 of each token is kept, in `<state_dir>/api-tokens.json`
(private regular file, re-read when it changes); the token is printed once. A known token that
is too narrow gets 403. Messages sent with a scoped token are attributed in the journal.

**Claude as a client.** `connectors/claude` is an MCP server run by Claude Desktop on the owner's computer, over this
same API. It takes a `message` or `read` token only (a wider one is refused by its prefix), requires a recognised
certificate, follows no redirect, and has no tool that approves, decides or administers. What agents wrote is given to
Claude as data, between random marks; long lists say how much they leave out. Stated limit: the master takes a mission
from any client for its owner's, so a Claude misled by a text it read could give one; approvals still hold.

### 3.11 Human approvals

An `exec` rule (written by the operator) or a pack command may carry `approval = true`. Each
run of such a command waits for a person's yes to that very run: the agent asks its parent over
the link; each parent checks that the child really holds that command under approval, appends
the child's name to the request's path and passes it up; the master keeps it
(`GET /api/approvals`, journal kind `approval`). The owner's token or an `approve` token answers
it once (`POST /api/approvals/{id}`). A refusal, no answer within an hour, a cut link or a
master restart means the command does not run. The program is checked again after the answer.
The flag cannot be dropped on the way down: a parent cannot hand a gated command to a child
without it. The request's text (arguments, reason) comes from an agent and is shown as
untrusted data. A run whose arguments cannot be shown as they are (more than 64, longer than
500 characters, or with control or invisible characters) is refused without asking. At most 50
requests wait at once, and at most 5 through any one child at each level. Stated limit: a parent
relays its child's answer, so a compromised intermediate host can answer for its own branch, over
which it already has authority; a signature by the master is planned.

### 3.8 Text sanitisation

Text from agents, providers, packs or remote hosts is data. One `clean` function (`src/lib.rs`)
strips control characters, terminal escape sequences, invisible, bidirectional-override, tag and
private-use characters, and bounds the length. It is applied to journal events, reported trees
and declared capabilities, provider and ssh output, pack manifests (a pack containing such
characters is refused) and every CLI error. The pack TUI shows every character in one column and
replaces anything else with `?`. The UI inserts all text as text, never as HTML.

### 3.9 Container hardening

An agent container (Decision 19) is disposable and started with no Linux capability, no new
privileges, a read-only root filesystem, bounded memory and process count, state in memory, a
mandatory numeric non-root `user`, only the mounts the target lists, and an image that is never
pulled implicitly. The Docker socket is never mounted into an agent container; a target that tries
is refused at load. Optional per-target settings are `memory`, `seccomp` (path of a syscall
filter), `network`, `agent_in_image`, `packs`, and mounts by `volume` with a mandatory `subpath`
(`per_agent`: only the directories granted to the agent, never the whole subpath).

A master that itself runs in a container can start agents in sibling containers when explicitly
given the host's Docker socket (Decision 36). Whoever takes over that master process then controls
Docker and therefore the host; such a master should hold no exec rule with free arguments.

### 3.10 Secrets for commands

Some commands need a credential: a read-only token to clone a private repository, an API key
for a tool. The rule is the one that already holds for model keys: **a secret never reaches a
model**. It goes to one command, for one run.

- **Where they live.** In the master's vault, one closed file per secret under
  `<state_dir>/secrets/`, out of every agent's reach like the rest of the state. The operator
  manages them from the "Secrets" page or the API: add, replace the value, enable, disable,
  delete. The value is written once; no route returns it.
- **What may receive one.** Only a command of an installed pack that declares the variable it
  reads the secret from (`secrets = ["AUDIT_READ_TOKEN"]` in `pack.toml`), with the plain
  settings that go with it (`env`, for instance the address the token is valid for). A pack
  can only declare variables under its own name (`AUDIT_…`), never one the system, the shell or
  a tool gives a meaning to. A hand-written rule in the configuration cannot declare one.
- **Who may use it.** The operator ties each secret to one command, one variable and a list of
  installed roles (and, if wanted, the master itself). The right travels with the command's
  rule: only an installed role brings it to an agent, a request from a model never does, and a
  child holds at most what its parent's rule holds. A role name of the form `pack/role` can
  only be an installed role the creating agent holds.
- **The way.** When an agent runs such a command, its process makes a throwaway X25519 key
  pair and asks over the link. Every parent on the way checks that the child holds the command
  with that secret, and writes what it knows: the child's role, and whether it runs on another
  machine. The master looks the secret up (command, variable, role, enabled) and seals the
  answer for the asker's key (X25519, HKDF-SHA256, ChaCha20-Poly1305); the agents in between
  relay what they cannot read. The value is set in the environment of that one command, kept
  nowhere else, and removed from the command's output before the model reads it. The journal
  records the fact, by name: which secret went to which command of which agent.
- **Elsewhere.** A secret is refused to an agent on an ssh target, or below one, unless the
  operator allows it for that secret: there it exists in the memory of an account the master
  does not hold.
- **Disabling** takes effect at the next run, everywhere: no agent keeps a copy.

What this does not guarantee: the command that receives a secret can do anything with it,
which is why only pack commands, reviewed and out of the master's reach, qualify. Output
redaction sees the exact value, not a transformed one. A role is given by a parent agent:
every agent able to create a role a secret is tied to can obtain a run of that command with
the secret, though not the value itself. A secret is saved for the program as installed: if
the pack is replaced, it is withheld until the operator saves it again. Agents under one account are not confined from each
other by the system (section 9).

## 4. Packs: commands and roles

A pack is a directory: a manifest `pack.toml` (`name`, `version`, `description`, optional `guide`),
scripts and text files. `[[command]]` entries name a script of the pack (`program`) and its
permitted `args`, using the patterns of section 3.2; `[[role]]` entries give a `name`,
`description`, `instructions`, the `commands` the role uses, the `files` that go with it and an
advised `model` and `target`.
Manifest fields are single-line, bounded and free of control characters, or the pack is refused.

| Command | Effect |
|---|---|
| `pack list`, `pack show <name> [--file f]` | What is available and what a pack would grant: commands, roles, role instructions, files. |
| `pack install <name> [--replace] [--allow-older]` | Installs beside the destination, then moves into place at once; writes `pack.lock`. Effective at the master's next start. |
| `pack remove <name>` | Removes only the pack's own files. |
| `pack verify` | Lists installed packs with their identifiers and checks hashes, as the master does at start. |
| `pack tui` | Full-screen browser over the same operations and checks: `i` install, `r` remove, `v` verify, `q` quit, each change confirmed explicitly. It shows whether the source is signed and how much of a pack's text has been read. |
| `pack keygen --out <file>`, `pack publish --from <packs> --out <dir> --key-file <file>` | For publishers: create a signing key (private part in a 0600 file) and write a signed repository. |

Sources: the packs embedded in the executable (`catalogue`, `audit`, `notify`, `inventory`, `code`, `docker`, `task`, `assistant`, `publish`, `prospect`, `watch`, `infra`, `debian`, `park`, `oversight`, `staffing`, `workshop`), a local directory
(`--from`, unsigned), or a signed repository (`--depot` with `--key`). Destination: `--dir`,
`TALIXIO_PACKS`, or `/opt/talixio/packs` as root with the dedicated account. An installed role is
named `pack/role`: `spawn_agent` with that name gives the child the role's instructions and
commands, while directories, budget and mission remain the master's choice within its own
capabilities. Installed roles are visible, read-only, through `GET /api/roles` (Decision 39).

**The `audit` pack.** Audits git repositories from outside and writes a report; it never
changes or runs the repository. Commands: `fetch-repo` (read-only https clone: no hook, no
submodule, no LFS; the git data is kept outside every directory agents can write, so a
tampered clone cannot make git run anything), `repo-map` (reproducible numbers about the repository),
`repo-git` (nine fixed read-only questions: `files`, `search`, `history`, `recent`, `commit`,
`show`, `diff`, `blame`, `authors`), `new-report` (one file for each part of the report, each
with one writer), `build-report` (assembles the parts into `report.md` and a self-contained
`report.html`; the headings come from the command) and `check-report` (resolves every file, line
and commit a report cites and prints the cited line; it does not judge). Roles: one `lead` per repository, which
creates `goal`, `code-reviewer`, `setup-reviewer`, `planner`, an `editor` that consolidates
(summary, gaps, contradictions between parts) and a read-only `verifier` that tries to refuse
the report. The parts on disk are the shared memory between agents. The pack
derives from Talixio AI Claude Auditor. A private repository is read with a token the operator
adds as a secret for `fetch-repo` (section 3.10), with the address prefix it is valid for; the
command offers it to no other address. First runs with a real model (an open-weight model of
middle size) showed reports whose citations existed but pointed at the wrong line: hence
`check-report`, and a clone kept apart from the one directory agents write in. A later run, on a
small repository, showed an agent spending its whole budget reading before writing anything: an
agent's budget counts every turn, and what it has read is sent again with each turn. Hence
bounded answers (`repo-git` cuts at 20,000 bytes, `history` gives the 200 oldest commits),
roles that write each part as soon as they have it, and a lead that resumes a stopped agent
from what is on disk rather than starting it again. The pack needs `git`, `bash` and `python3` where the agents run (`examples/audit` has an image).

**The `docker` pack.** Lets the master build the place its agents work in. Some packs need
tools the master's container does not have; such a pack brings a `Dockerfile` that installs
them. `build-image <pack>` builds the image `talixio-pack-<pack>` from that Dockerfile and
adds the agent's executable, the installed packs at the path the master knows them by, and an
account without rights. One role, `builder`. An agent gives a pack name and nothing else: what
goes into an image is the text the operator installed, never one a model wrote. A `docker`
target then names the image, and `packs = ["audit", "notify"]` gives it every command of those
packs as its ceiling. A lead created on that target works, with the agents it creates, in one
disposable container per audit; the master stays without tools. A volume mount marked
`per_agent` is never shown whole: each container gets only the directories its agent is
granted under it, so two audits share nothing. The container does reach the network. Creating an agent on a target
whose image is missing, or holds another version of the agent, answers at once and says how
to build it. A pack may declare a
`timeout` (seconds, 1800 at most) for a command slower than two minutes; neither the
configuration nor an agent can. This mode needs the Docker socket on the master (Decision 36),
and a build downloads a base image and runs the Dockerfile with network access: the operator
reads a pack's Dockerfile before installing it.

**The `task` pack.** Lets an agent make the container a job needs, with nothing installed per
job. `build-task <name> <directory>` builds the image `talixio-task-<name>` from a directory
the agent wrote itself: a free Dockerfile and its files. `run-task <name> <directory> [words]`
runs that image on a copy of the directory and brings back what it left. Two roles, `worker`
and `worker-net`. What holds: an agent still runs pack commands only, so what executes is what
the image says, inside a disposable container with a read-only root, no Linux capability, an
account without rights, bounded memory, processes and time, no mounted directory of any
machine (one directory copied in, plain files copied back, 200 MiB at most) and no secret.
Where: on a machine of its own through ssh, given by the operator as a secret of the two
commands (private key, address, and the host key the machine must show; section 3.10), in
which case the master needs neither the Docker socket of its machine nor any privilege; or,
when the operator writes so in that secret, on the Docker the master was given, for trials.
With no setting at all the commands refuse, so a key that fails to arrive never moves a build
onto the master's machine. A run has no network unless the
operator sets `TASK_NETWORK=open` beside the secret of a role, and never on the master's own
Docker. Images of roles with network are named apart, so an agent without network cannot
replace an image that runs with it. The accepted risk is stated in the guide: a build runs, as root in a build container
with network access, what a model wrote, hence the separate machine that holds nothing else.
One container at a time; compose files and clusters are not handled.

**Files of a role, commands of another pack.** A role may list `files` of its pack (a
Dockerfile, a configuration file). The agent created with that role gets one more tool,
`role_file`: read one of those files, or copy it byte for byte where the agent may write. The
file is checked against its installed fingerprint at each use, and the packs directory stays
closed to the file tools, so an agent reaches the files of its own role and no other. They
are not a place for anything confidential: an agent that may create the role can read them
through it. A role
may also name a command of another installed pack (`commands = ["task/build-task"]`): a small
pack with one role, a Dockerfile and settings, and no script, then stands on the commands of
`task`. The master does not start if a named command is not installed. Files that go with a
command need nothing new: a command reads them from its pack's directory.

**The `workshop` pack.** Lets agents prepare new packs while installing stays the operator's.
Three roles. `author` writes a pack in its directory; the format and the writing rules reach it
as a file of its role. `security` reads a pack whole and tries to refuse it; it only reads.
`catalogue` keeps a shelf: a copy of each submitted pack under its identifier, its reviews,
and a ruling. Four commands. `check-pack` reads a directory with the very code of the
installation and lists the places a reviewer must read, without judging. `submit-pack` stores
the copy. `rule-pack` records "accepted" or "refused" with the review, after checking that the
copy is still the one submitted, and lays an accepted pack out under `<shelf>/accepted`.
`list-shelf` shows the shelf and flags a copy changed after its ruling. Nothing here installs
anything: section 3.5 holds unchanged. The operator, outside the master, runs `pack show
--from <shelf>/accepted`, compares the identifier with the review, reads, and installs. That
reading, on a copy taken out of the agents' reach, is the control: reviewers are models, and
everything the shelf says was written by agents. The commands guard against slips (a changed
copy, a review of another content, an existing pack's name), not against an agent that means harm.

**The `notify` pack.** Sends work out of the cluster. `send-mail <file> [subject]` sends one
file as an attachment (10 MiB at most) over an encrypted SMTP connection only;
`send-webhook <text file> [title]` posts the start of a text to an incoming webhook (Slack,
Discord, Teams, or an https address that takes JSON). One role, `sender`. The split is the
point: an agent chooses the file, among those it may read, and a subject; the operator chooses
everything else, once, as a secret with settings beside it (section 3.10): the mail account,
the sender, the recipients, the webhook address and its kind. Nothing in a request, a file or
a report changes where things go; the commands follow no redirection and use no proxy. The
accepted risk is stated in the pack's guide: an agent holding these commands can send any file
it reads to those recipients, so the role goes only to agents that read nothing the recipients
may not see. Tried against local fake servers only, so far.

**The `inventory` pack.** Reads a Talixio Inventory (European cloud and dedicated-server offers,
refreshed by the inventory itself) to propose where to host a workload. `cloud-offers` takes
up to six filters written `key=value`, each key from a fixed list and each value checked
against its own pattern, and prints the matching offers one per line; `cloud-providers` prints
the followed providers and the freshness of their data. One role, `scout`, which answers with
two or three options and what each trades. The inventory's address and API key are an
operator's secret with a setting beside it (`INVENTORY_API_KEY`, `INVENTORY_URL`: https, or
plain http on the same machine only); no redirect is followed; provider text is printed as
bounded, printable data. Read only: nothing in the pack orders or rents anything. Tried
against a real inventory running locally on its published snapshot.

**The `code` pack.** Starts Claude Code sessions on projects the operator lists
(`CODE_PROJECTS`), each in a disposable container built from the pack's own Dockerfile
(`code-image`, image `talixio-code:<pack version>`, Claude Code at a pinned version). `code-start
<project> <topic> <brief>` returns at once with a session id; `code-wait` (until it ends, ten minutes at most), `code-status` and
`code-result` follow it. Inside, a script running as root with few capabilities reads the session's file
(copied in before start, never on a command line or in the container's environment), clones,
creates `fleet/<topic>-<date>`, and runs Claude Code as an account without rights, with no
capability and managed settings it cannot change. The git token stays in a root-only file and
is handed to git by a root-only helper: Claude Code never sees it and cannot push. When Claude
Code ends (or `CODE_MAX_MINUTES` passes), the script commits what is left and pushes
`HEAD:refs/heads/fleet/…` to the listed address, never forced. `CODE_MAX_PARALLEL` caps running
sessions on that Docker. Stated limits: Claude Code's own token is in the container (it needs
it); the session's network is open unless the operator lists hosts (below); the protected main
branch on the git server is the real barrier. The deny rules in Claude Code's managed settings are a guide for the model, not a
barrier. Root's git never runs in the tree the model wrote: the model's work comes back as a
bundle, fetched into root's own bare copy and pushed from there, after every process of the
agent's account is stopped, so the model's git configuration cannot redirect the push.
What a session prints reaches the agents as text: letters of every language stay, while control,
invisible and direction-changing characters become `?`, and an answer over 12,000 characters says how much of its beginning is cut.
Before Claude Code, the script runs the project's `tools.sh setup` if there is one, as the same account and behind the same firewall, for fifteen
minutes at most: the account's home, with the Claude sign-in, is root's and closed meanwhile, and nothing it started is left when Claude Code begins.
A failure is told to Claude Code, not to the caller.
`run-apart` hands a folder and a script to the root script, which runs them as a second account (`apart.sh`): the firewall refuses it every
packet, the loopback included; the first account's home and tree, and the folders every account may write, are closed to it.
Not offered when one of these walls cannot be built.
`code-start` given an earlier session's branch (`fleet/<topic>-<date>`) instead of a topic
continues it: the new session clones that branch and pushes it again as a fast-forward, one
session per branch at a time. With `CODE_EGRESS_HOSTS` (a list of hosts, `host`, `host:port` or
`.domain`), the session's way out is restricted: the container gets `NET_ADMIN` for its own network
namespace; the script (root) sets a firewall that lets Claude Code's account reach the loopback only
(no name server either) and runs a proxy there that opens tunnels to the listed hosts and
`api.anthropic.com` only, never to a listed name that resolves to a private, loopback or link-local
address. If either cannot be set up, the session does not start; the hosts refused are in the
result. Optionally (`CODE_BOARD_URL`, `CODE_BOARD_TOKEN`), the script tells the assistant's agent board,
as a Claude Code hook would, when the session starts (its brief), ends its work (result, commits,
branch) and ends, and what the session cost (Claude Code's estimate, for the board's share of the
plan among every session); the board token stays in a root-only file. A command receives at most 12
secrets and settings (was 8). With `CODE_OPEN_PR` (`draft` or `ready`, GitHub addresses only), the
script also opens the branch's pull request after the push, from root, with the same token
(`open-pr.js`: one read of the branch's open pull requests, reused when there is one, one read of the
default branch, one request that opens it; nothing that merges, closes or edits). The token then needs
"pull requests: write"; merging stays a person's (Decision 62). GitLab projects get a merge request the
same way. Each project may carry rules after its address (Decision 64): `client` (refused, unless
`client=claude`), `europe` (refused: Claude Code runs outside Europe), `worker`, `ask=N`, `live`, `companion`, `base=…`, `max=N`, `pr=…`, `gitlab`; `code-status` lists them.
**An agent that codes itself** (Decision 87): the role `code/worker` does the work in the cluster's own loop, with the model its
parent chose, on a project marked `worker` (never `client` or `europe`: a command cannot tell which model reads the code).
Three commands run the session script in a disposable container, without Claude Code (`worker.sh`): `code-take` brings the
project back as plain files; `code-try` runs a script on a copy of them, without any secret in the container; `code-send`
clones again, lays the files over the commit they came from as the account without rights, and hands over to the same
collecting and pushing as a session (bundle into root's copy, CI files put back, one branch, never forced). The files are data
on both sides: links, devices and git folders are dropped before anything reads them. The note `code-take` leaves
(`.talixio-take`: project, branch, commit) is checked again, never believed. `code-take` makes its directory itself, so that
what is pushed is never the agent's own folder with its notes; a role whose commands write is not created without a folder.
The image holds what a project's tests need: node, Python, PHP, PostgreSQL (started by the account
without rights, on the container's loopback) and Chromium driven by Playwright (Decisions 91, 92), for Claude Code
sessions too. The browser runs as the account without rights, without its own sandbox (the container is the sandbox), behind the
same wall as the rest of that account; both kinds of coders are told to open a page they changed and to use it.
Being told is not enough for Claude Code: when a session changed a page and started no browser, it gets one more turn of the same
conversation to open it, after its work was pushed (Decision 96, not in a live session).
**Questions and replies** (Decision 82): with a board, a session's turn that ends on a line `QUESTION: …` is pushed, shown on
the board with its question, and kept open for the answer (`ask=N` minutes, 30 by default, inside `CODE_MAX_MINUTES`).
`board.js` (root) polls the board; the answer becomes the next prompt of the same Claude Code conversation
(`--resume`), after every process of the last turn was stopped. A reply written while it works is read at the end of the
turn; a stop asked there ends it. The board shows the tool in use from Claude Code's event stream: a command, a path or an address, cut, never a
file's content. The protocol is the board's own, already used by sessions on the person's machines, and knows nothing of Claude.
**Live sessions** (Decision 81): `code-start … live`, on a project marked `live`, opens Claude Code with Remote Control
instead of its print mode, so that the person follows it and talks to it from the Claude app. Remote Control refuses the
long-lived token, so the session runs on a sign-in the person made by hand, once for all projects, on the sessions machine
(`fleet-live-login.sh`, a Docker volume; the master never receives it). `live.sh` gives Claude Code a terminal, watches
its hooks for the end (`/exit`, N minutes of silence, the time limit) and stops it if it never takes up the task; cloning, pushing and
the pull request are those of any session. The volume is cleaned before each session (sign-in and the person's own
answers kept; hooks, MCP servers and transcripts removed), never for a client's
project, never without a list of hosts (the usual package registries are added to the operator's); claude.ai connectors and messages between sessions are off. Tried with the
real Claude Code on a fake model for the terminal, the hooks and the settings, then as a companion with a real sign-in,
Remote Control and a real Docker. While it is open, its commits are pushed
after each answer (a bundle made and read as the account without rights, no process stopped), and the board shows the answer;
a reply from the board is typed into its terminal as one pasted text, without control characters, under a line of ours.
**Sessions that stay open** (Decisions 92, 93): on a project marked `companion`, live sessions without a time limit, each with a name,
its branch `fleet/<name>` and its own memory volume, outside `CODE_MAX_PARALLEL` (as many as the machine has gigabytes, less one).
Started again, one resumes its conversation: the cleaning of its volume then keeps, as plain files, the conversation named in
`.companion` and the notes (`*.md`), nothing else. The sign-in is alone in the volume `talixio-code-login`, mounted in each of them
(`CLAUDE_SECURESTORAGE_CONFIG_DIR`): Claude Code renews it under its own lock, so it must be one file that all see, never a copy;
`open.sh` moves there one made for a single project. Any session can write there, so whose account it is gets asked from Claude's
server (`account.js`) before each session and each time the file changes, and compared with the one noted on the label of a volume no
session mounts. A line `name=https://<forge>/<owner>/*|…` opens a whole account: `find_project`
asks the forge, with its token, for the repository of that name; a line of its own always wins, by the forge's number when the address differs.
`code-stop` leaves a file only root can write in the container; the session script ends the session as `/exit` would, and pushes.
**Sessions without a model**: `GET` and `POST /api/sessions`, `GET /api/sessions/projects`, `POST /api/sessions/{id}/stop`
(`src/sessions.rs`) run those commands with the secrets of the role `code/lead`, as a person's own act: listing takes the scope `read`,
opening and stopping `message`. They run nothing but these four commands, with checked arguments, and are written in the journal.
**The night's change of image** (`keep_current`, same file; `[sessions]`): at `renew_hour`, `code-status outdated` lists the open sessions that
run another image than the master's, with the branch each came from and since when nothing happened there (`idle`, a file only root writes: touched
after an answer, removed when somebody writes, absent when it asked something or the forge refused its work). For those idle for two hours, the start is first tried
without doing it (`--could-again`), `code-stop --idle=…` looks again and fails unless all the work left, then they are started again with
`--again`. No agent can give those arguments: no task and no turn, the conversation taken up. A start that fails is tried again for two hours.
**The repositories a person chooses** (`src/projects.rs`): `GET /api/sessions/repositories` runs `code-repos --all`, an argument no form
of the pack gives an agent: the projects, then whatever else the git tokens reach. `POST` takes one of those addresses, never another, and
a state (`open`, `closed`, `client`), with the scope `approve`. The master keeps the choices in `code-projects.json` and lays them over `CODE_PROJECTS`
each time it hands that setting to a command: one rule more on every line of the operator's for that repository, else a line with fixed rules
(`companion|pr=draft|chosen`). A refusal of the operator's (`client`, `europe`, `closed`), written before or since, wins (`shield` in `code-repos`): by the
address however it is written, the forge's number, the whole account with its sub-groups, or the project whose token serves the repository. Rules only the
master writes: `closed`; `chosen`, whose name stays its own once given;
`id=<n>`, the forge's number, which a new name does not change; `token=<project>`, when the forge's only token was given for that project, checked
to be on the same forge. The volume of a session's memory is marked with its repository: another one under the same name is refused it. If the file cannot be read, the commands get no list, so no project.
**The git tokens a person gives** (`src/tokens.rs`): `POST /api/sessions/tokens` takes the token of one forge, that the master already knows (GitHub, GitLab, or
one its `CODE_PROJECTS` names), has that forge say whose it is (`code-repos --tokens`), then keeps it in `code-tokens.json`, private to the master's account, and lays it
over `CODE_GIT_TOKEN` each time it hands that secret to a command. A project's own token stays that project's. No route, journal line or error gives a token back:
`secrets::redact` takes out each token of a list. If the file cannot be read, the operator's tokens stand.
`CODE_GIT_TOKEN` may be a list, by project or by forge: `git_token` (`project.sh`) hands a container that one token only.
First setup, in order: `docs/GETTING-STARTED.md`. Tested with a fake `claude` and a local repository; not yet with a real Docker and
subscription.

## 5. Operating modes

**Service** (Decision 28). `talixio-agent service install` writes the service definition and
starts it; `--print` shows what would be done. On Linux: a systemd user unit when run as an
ordinary user; as root with `--user <account>`, a system unit under that account, after checking
that the executable, the configuration and all their parent directories are owned by root or the
account and closed to others; as root without `--user`, the dedicated account of section 3.5. On
macOS: a per-user launchd agent. On Windows: a scheduled task at logon, without elevation or
restart after failure. No secret is written into a definition.

**Docker.** `Dockerfile` builds a `FROM scratch` image holding only the static executable and a
default configuration (`docker/talixio.toml`). The master runs as uid 65532; `/data/work` is the
only directory open to agents and no command is granted (Decision 29). `docker/Dockerfile.claude`
adds what the `claude` command needs. `docker/Dockerfile.navigateur` builds an agent image with
only Chromium and its driver, used through a `docker` target with `docker/chromium-seccomp.json`,
so that a browser runs in the agent's disposable container, never beside the master (Decision
35). `tools.sh` wraps building and running these images, and installs packs into a host directory
that the master receives mounted read-only.

**Scheduled tasks** (Decision 33). An instruction written in advance by the operator, delivered to
the master at fixed times (`hours`, `daily`, `weekly`) as an ordinary message; it grants nothing.
Tasks are managed only through the API; no agent tool can touch them. At most 32.

**The Debian package** (Decision 79, 0.58.0). `talixio-fleet` (amd64, arm64; `packaging/`) brings the executable and the setup
scripts to `/usr/lib/talixio-fleet`, and nothing else: no setting, no secret, no file in `/etc`, `/var` or `/opt`. Its postinst
runs `fleet-update.sh`, which treats the installation as a transaction: a copy of the executable, packs, configuration and
state; the new version put in place by `fleet-master.sh`; secrets confirmed; the sessions' image; `fleet-check.sh` compared
with its result before. Any failure, or a check that passed before and no longer does, puts everything back and makes apt
fail. The preinst refuses while a mission runs, so an ordinary `apt upgrade` never cuts one.

**One name, one version** (Decision 94, 0.72.0). The system service is `talixio-fleet.service`:
`talixio-agent.service` is also the unit of Talixio Backup's agent, which ours hid. `service install` writes the new unit, then stops
and removes the former one, only if it is ours (its command line says so); a user's own service keeps its name. Going back to an
older version puts its unit back under the new name, never two. A tool that decides the version of a machine calls
`fleet-update --to <version> --sha256 <sum> --when-idle`: same transaction, a checksum kept outside GitHub, exit code 75 when
something is at work.

**Updates without a terminal** (Decision 89, 0.66.0). Off until the person runs `fleet-auto button` or `fleet-auto auto` as root.
The master still cannot install anything: `POST /api/update` drops an empty file in its state directory, which a systemd path
unit watches as root. `fleet-auto.sh` then runs `fleet-update.sh`: the latest published release, checksum verified, same
transaction. Nothing is read from the request. An hourly timer (or `POST /api/update/check`, 0.73.0) looks for a new version, and in `auto` installs it when no
mission runs and no agent is at work, the night after announcing it (Decisions 90 and 101). A version that failed, or that the person went back from, is only tried again on request.
Root writes the outcome outside the state directory; `GET /api/update` serves it, bounded and cleaned (`src/update.rs`).
The checksum comes with the release, which is not signed: whoever holds the GitHub account can publish. The notice answers
that: eight hours at least, then 3 am on the master's clock (`FLEET_NOTICE_S` sets another one); it is counted by the machine from its first look at that very file (version and checksum, kept by root), a replaced file
starts it again, and only the announced checksum is installed, by the button too. A newer version takes the place of the announced one
only when that costs no wait: otherwise each keeps its night, and publishing several times a day no longer puts everything off. `POST /api/update/hold` drops a second empty
file that puts the announced version aside until someone asks for it. Stated limits: it only
helps a person who reads the notice, and an agent turned against the master's account could press the button for a stolen release.

**Permanent agents** (Decision 30). `spawn_agent` accepts `permanent: true`, at the master only.
The master stores the creation request and replays it at each start through the ordinary creation
path, so every check is made again. A local permanent agent keeps its identifier and its memory;
its conversation is not restored. Ordinary agents do not survive a master restart.

**Releases** (Decision 27). Each version tag builds executables for Linux (x86_64 and ARM,
static), macOS and Windows, and the Debian packages of the master, published with `SHA256SUMS` and install scripts that verify the
checksum. The checksum is published alongside the executable; releases are not signed. The macOS executables are tested, built and
added a little later by a workflow of their own (`release-macos.yml`): the other files do not wait for a macOS machine.

## 6. HTTP API

Served by the master only, on `listen`, over HTTPS. Routes marked "no token" are public; all
others require `Authorization: Bearer <token>`. This API is what the web interface and the CLI
use. **It is not yet a stable interface**: paths and payloads may change between versions.

| Method | Path | Purpose |
|---|---|---|
| GET | `/link` | WebSocket endpoint for child agents (link authentication, not the API token). Present on every listening agent. |
| POST | `/bridge` | Callback of the `claude` tool bridge; per-turn token; can only submit that turn's tool calls. |
| GET | `/`, `/app.js`, `/app.css`, `/sans.woff2`, `/mono.woff2`, `/icon.svg`, `/manifest.webmanifest` | The embedded web interface (no token). |
| GET | `/api/health` | Liveness (no token). |
| GET | `/api/tree` | The tree: each agent's name, role, state, host, OS, IP, capabilities, tokens and service calls used, children. |
| GET | `/api/activity` | Journal events after a given event (`after`, `limit`). |
| GET | `/api/events` | The journal as a Server-Sent Events stream (`after`). |
| POST | `/api/messages` | Sends a message to the master (`text`). |
| POST | `/api/agents/{id}/stop` | Stops an agent and its descendants. |
| GET | `/api/releases` | Running version and release notes. |
| GET, POST | `/api/update` | The mode of updates without a terminal, the published version when newer, and how the last update went (scope `read`); asks the machine for the latest version, without any parameter (scope `approve`; refused when off, already asked or running, or while a mission runs). |
| POST | `/api/update/hold` | Stops the version that `auto` announced from being installed by itself, without any parameter (scope `approve`; refused when nothing is planned). |
| POST | `/api/update/check` | Looks for a new version now instead of within the hour, without any parameter (scope `approve`; refused while an update runs or less than five minutes after the last look). |
| GET, POST | `/api/sessions` | The open code sessions, with their project, branch and address in the Claude app (scope `read`); opens one: `project`, and if wanted `name`, `branch` (where it starts), `task` (scope `message`). 400 with the command's own reason when refused. |
| GET | `/api/sessions/projects` | The projects a session can be opened on, with their rules, those of a whole account included (scope `read`). |
| GET, POST | `/api/sessions/repositories` | Every repository the git tokens reach: name, address, `state` (`open`, `closed`, `client`, `europe`, `listed`, `new`), `via`, `locked`, `merge` (the fleet merges what a session asks for there), `merge_locked` (why that cannot be changed here: `client`, `europe`, `closed`, `new`, `settings`, `fleet`; empty when it can); and the forges that did not answer. Sets one: `address`, and `state` or `merge`; the answer holds `warning` when open sessions could not be told of a refusal. Scope `approve` for both: clients' names are among them. |
| GET, POST | `/api/sessions/tokens` | The git tokens, without their values: `forge`, `project` (one given for that project alone, in the settings), `who`, `until`, `scopes`, `fault`, `given` (from here). Gives one: `forge`, `token`; refused by its forge, it is not kept. Scope `approve`. |
| POST | `/api/sessions/tokens/remove` | Forgets the one given from here (`forge`): the operator's serves again. Scope `approve`. |
| POST | `/api/sessions/{id}/stop` | Ends an open session once its work is pushed (scope `message`). |
| GET | `/api/models` | The master's models, its default model, and the catalogue of providers and models with their connection and activation state. Never a key. |
| POST | `/api/providers/{id}/connect` | Tries a key (`key`) at the catalogue's address for the provider, then stores it. |
| POST | `/api/providers/{id}/disconnect` | Removes models activated from the UI and deletes the key; refused while an agent holds one. |
| POST | `/api/providers/{id}/oauth` | Starts a browser authorisation (`callback`); returns a URL. |
| POST | `/api/providers/{id}/oauth/finish` | Exchanges the code (`code`) for a key that only the master sees. |
| POST | `/api/models/activate` | Activates a model of a connected provider (`provider`, `model`, optional `alias`, `calls`). |
| POST | `/api/models/replace` | Replaces a model that stops (`provider`, `model`) by one of those proposed (`to`), or keeps it (`to` absent). |
| POST | `/api/models/{alias}/deactivate` | Deactivates a model activated from the UI; refused while an agent holds it. |
| POST | `/api/models/{alias}/default` | Makes this model the master's own; refused if the configuration fixes `model`. |
| GET | `/api/roles` | The role directory (agents created, at most 500 entries) and installed pack roles. |
| GET | `/api/catalogue` | The installed packs (commands, roles, files, names of expected secrets), the deployment targets (name, kind, host, image, packs, allowed programs; no key, no account) and the shelf of proposed packs as untrusted text. Read-only. |
| GET, POST | `/api/tasks` | Lists scheduled tasks; creates one. |
| POST | `/api/tasks/{id}`, `/api/tasks/{id}/delete`, `/api/tasks/{id}/run` | Updates or deletes a task, or delivers its instruction to the master now. |
| GET, POST | `/api/secrets` | Lists the secrets (never their values) and the commands that accept one; adds a secret. |
| POST | `/api/secrets/{name}`, `/api/secrets/{name}/delete` | Changes a secret (value, roles, settings, enabled) or deletes it. |
| GET, POST | `/api/missions` | Lists missions given through the API; gives one (`objective`, `criterion`; scope `message`). The master closes it with its `finish_api_mission` tool. |
| GET | `/api/missions/{id}` | One mission: state (`running`, `achieved`, `impossible`, `stopped`), result, evidence, tokens spent by the whole tree while it ran (an upper bound when missions overlap), last lines of the master's thread, files delivered (`files`). |
| GET | `/api/files?mission=` | The files agents delivered, newest first: id, name, title, agent, mission, size, SHA-256. Scope `read`. |
| GET | `/api/files/{id}` | The content of one, always as a download of plain bytes. Scope `read`. |
| POST | `/api/missions/{id}/stop` | Stops a mission (scope `message`); the master is told. |
| GET | `/api/missions/review` | The monthly review: up to `n` (default 5) missions closed in the last `days` (default 30), drawn at random, each with result, evidence and the master's thread. Scope `read`. |
| GET | `/api/improvements` | The improvement notebook: the agents' proposals (target, proposal, evidence, state), newest first. Scope `read`. |
| GET | `/api/teams` | The team factory: proposals (with problems and review), team roles in force (version, offered, how their agents did) and the history of versions. Scope `read`. |
| POST | `/api/teams/drills` | A drill for the reviewer, or for an auditor with `"for": "auditor"` (`kind` optional); scored in `GET /api/teams`. Scope `message`. |
| POST | `/api/teams/trials/{name}` | Ends an A/B trial (`decision`: `adopt` or `drop`, `note`, `force`). Scope `approve`. |
| POST | `/api/teams/proposals/{id}` | A person decides on a team proposal (`decision`: `approve` or `refuse`, `note`, `force` to approve one not reviewed). Scope `approve`. |
| POST | `/api/improvements/{id}` | A person decides on an open proposal (`decision`: `accepted` or `refused`, `note`). Scope `approve`. Applying it stays a person's act. |
| GET | `/api/audit` | The tree's indicators, computed without a model: per agent its state, depth, tokens, calls, silence, and from the journal its missions done or impossible, questions and errors; a short synthesis (`summary`). Scope `read`. |
| GET | `/api/spend` | Calls, failures and tokens sent to providers, per UTC day and model alias, with provider and model (`days`, default 7, at most 400); caps and use of `claude` turns. Counts only, no price. |
| GET | `/api/approvals` | Runs waiting for a person's approval, and recent answers. |
| POST | `/api/approvals/{id}` | A person's answer (`decision`: `approve` or `refuse`, optional `note`; scope `approve`). |

Scopes (section 3.7): every read route except `/api/secrets` needs `read`; `/api/messages`,
`/api/agents/{id}/stop` and the mission routes need `message`; answering approvals and
asking for an update need `approve`; everything else needs `admin`.

## 7. Design decisions

| No. | Decision | Rationale |
|---|---|---|
| 1 | One executable for master, children and CLI. | Nothing else to deploy or remove on a target. |
| 2, 3 | The child connects to the parent; per-child secret on standard input, proven by HMAC challenge-response in both directions. | The parent never needs to reach a child; the secret is never on a command line or on the wire, and a false parent learns nothing. |
| 4 | Model keys never leave the master. | A compromised child or target holds no key; all spending is counted on one path. |
| 5, 6 | Capabilities attenuate; the parent fixes the child's model and target; every started process gets a cleaned environment. | No sequence of spawns can widen rights. |
| 7, 8 | A child's declarations are not believed; only `ask_parent` and `finish_mission` reach the parent's conversation. | What a child says is data for its parent, never an order. |
| 9 | TLS 1.3 everywhere with self-made certificates and fingerprint pinning; the proof of the shared secret includes the fingerprint. | Encryption and authentication without operating a certificate authority; no eavesdropping or relay. |
| 11, 12 | Granted directories are real paths, files are opened without following links; each message is wrapped in a tag with a per-agent random marker. | Links cannot widen a grant; content cannot impersonate another speaker. |
| 14, 16 | Embedded SQLite, one database per agent, reachable only through memory tools; the start of a conversation never changes. | Durable memory without an external service; provider prompt caching stays effective. |
| 17–19 | Off-machine, the target's ceiling bounds capabilities and only the master deploys; ssh is non-interactive with known hosts only; containers are disposable and closed. | The operator, not a model, decides what a remote machine exposes; no trust on first use. |
| 21 | Static deployment executable (musl). | No dependency on the target's distribution; cost: slower allocator, no NSS name resolution. |
| 22 | React/shadcn UI, built output committed and embedded, strict CSP. | Building the executable needs no Node toolchain; the page holds no secret. |
| 23 | Sealed child configuration. | A child never starts with anything other than what its parent wrote, in transit or at rest. |
| 25 | Service models go through the master, counted in calls per nature. | Keys stay at the master; a duration or size cannot be measured reliably before a call, a call count can. |
| 26 | Providers and models are connected from the UI at run time; keys go only to catalogue addresses. | No restart or file edit for routine operation; the page never chooses where a key is sent. |
| 30, 33 | Permanent agents are re-created by replaying the creation request; scheduled tasks are operator instructions managed only through the API. | Nothing is restored without passing every current check; agents cannot schedule themselves. |
| 28, 31 | The master installs as a system service and never runs as root; it receives its model like any other agent. | A master can start with no key and be configured from the UI; the configuration keeps the last word. |
| 32 | Claude subscription only through the official `claude` command. | Subscription credentials are handled by the vendor's own program, never by this one. |
| 35, 36 | A browser lives in the agent's container, never beside the master; a containerised master may start sibling containers through the Docker socket, on explicit option. | Page scripts run in a disposable container; isolated contexts without Docker-in-Docker, at the cost stated in section 3.9. |
| 37–39 | Packs are installed by the operator, never by the master; hashes verified at start and at each call; installed roles are shown read-only; with the dedicated account, everything the master reads is owned by root. | The master cannot extend its own powers, and file ownership enforces it. |
| 46 | The master builds the image its agents work in, by a pack command, from the Dockerfile of an operator-installed pack. | Tools live in a disposable agent container, not beside the master; no model writes what gets installed. |
| 47, 48 | An agent builds and runs containers from a Dockerfile it wrote, through two pack commands, on a separate machine by ssh or on the master's Docker; a role brings files and may use commands of another pack. | No pack to install per job, while an agent still launches nothing but pack commands; the operator decides where builds run and whether a run has network. |
| 49 | Agents write packs, a reviewer agent tries to refuse them, a catalogue agent keeps them with a ruling; installation stays a manual act outside the master. | New commands and roles can be prepared by the cluster without the master ever gaining a command by itself. |
| 50 | Files go up the link on the parent's request (`fetch_from_agent`), answered by the child's process from the agent's own read rights. | Work done on another machine must be able to reach the master's machine without a shared disk. A parent could already have its child read a file and report the text: the pull adds bytes and volume, not a new right, and both are bounded and checked on each side. Pull rather than push: the parent chooses when and where, so a child cannot fill its parent's disk. |
| 51 | The interface lists machines, agents, roles, commands, packs and proposals separately, each linking to the others; one read-only route feeds the catalogue pages; the shelf is read as untrusted text. | One page per thing stays readable as the cluster grows; seeing a proposal must never be a way to put it in service. |
| 52 | The assistant drives the master through the API with scoped tokens; missions are API objects closed by the master; the master counts spend but holds no price; `claude` turns have a hard cap (4 at once by default); gated commands wait for a person's approval relayed up the tree. | The client that a person talks to must never hold the keys, and no autonomous chain should reach a mail, a publication or a payment without a person's yes. Quotas and prices are kept by the assistant. |
| 62 | A code session may open its branch's pull request (`CODE_OPEN_PR`), from the root script with the git token Claude Code never sees; it never merges. `code/lead` follows a development objective over several sessions on one branch and reports in a few sentences that can be read aloud. | A development objective given by voice ends in a pull request a person reviews, without giving the model the token or the merge. |
| 63 | The assistant's library is read with one token per role, its folders, and optionally the person's yes for each new file; the assistant journals each request. | The team's memory follows the least privilege per agent, and the person sees and decides what is read. |
| 64 | Each code project carries the operator's rules (`client`, `europe`, `max=N`, `pr=`, `gitlab`); a Europe-only project is never given to Claude Code; a client's repository gets its rule before the agent's brief; GitLab merge requests as well as GitHub pull requests. | Client work goes through the same sessions under per-project limits the owner sets, without a separate system. |
| 70 | Teams are composed by predefined, versioned roles (`staffing/architect`, `staffing/reviewer`), reviewed, then approved by the person; team roles only reuse installed commands and inherit secrets only from their template. | The fleet grows with the objectives without anyone writing roles by hand, and nothing changes a team or widens a right without the person. |
| 72 | Team roles and their reviewer are judged on measured figures: a role ledger, drills with known answers, and an A/B trial before a new version is adopted. | Each level of audit is bounded by numbers the person reads, not by one more opinion. |
| 78 | Claude drives the fleet through a local MCP connector over the API, with its own `message` token. | Nothing new listens on the Internet and the master is unchanged; the assistant and Claude see the same missions, and only the person approves. |
| 79 | The master is a Debian package whose upgrade is a transaction: copy, install, check, or everything back. | Updating took five steps by hand; one command must be as safe as a careful person. |
| 80 | The team's machines are created by talixio-debian, in one park per token; the pack only asks. | An agent that needs a machine gets one without a person's yes, because what it may not exceed is enforced by a system it cannot change, and the person sees it all in one console. |
| 82 | A code session asks its question on the assistant's board, not in the coding tool's own app. | The person answers every agent in one place, and another coding tool can take part the same way. |
| 83 | Agents of different branches write to each other through their parents, where each parent opened it, for a number of messages. | Work done in parallel needs a word between workers; a direct channel would escape the journal, the stop and the parent's say. |
| 84 | An agent delivers files, kept by the master with the mission. | The result of a mission is often a document, not a text; the person and the assistant must find it without a shell. |
| 85 | A configuration file of talixio-debian is changed by a command whose arguments are the lines that change. | The approval then shows exactly what will be written, instead of a command to trust. |
| 86 | One harness for every model and every trade, each part of it measurable; what a trade needs stays in its role and its pack. | Published comparisons find no harness ahead on every kind of work, and general ones doing office work as well as code; a part whose gain cannot be measured is only cost. |
| 87 | An agent may code itself (`code/worker`: `code-take`, `code-try`, `code-send`), on projects the owner marked `worker`; the project's code runs only in containers without secrets, and the push is a session's. File tools gain `edit_file`, `search_files` and partial reads. | The same coding task can be given to Claude Code or to any model, and compared, without a model key or a git token near the code that runs. |
| 88 | A model that stops is replaced behind its alias, by itself when an inventory calls the replacement equivalent, after a person's yes otherwise. | Providers retire models every few months; an agent that names one would stop on that day, and nobody reads each provider's page. |
| 89 | The machine updates the master when asked through the API, or by itself when nothing runs; off by default. | The person no longer opens a terminal for each version, and the master still has no right to install: it can only ask for the latest published release. |
| 91 | Whoever codes has a browser and is told to use it; an agent is told before its token budget ends. | On real tasks, changes that broke a page passed every test their author could run, and finished work was lost with the budget. |
| 92 | A project may have a companion: one live session that stays open, keeps its conversation and notes, and is reached from the Claude app and from the assistant alike. | The person works on a project over days, by either way; a session that forgets everything each evening would not replace the one they keep open themselves. |
| 93 | One Claude sign-in and one line for a whole account; open sessions by name, as many as asked, started and stopped by a person through the API without a model. | The person says "open a session on X" and nothing else: a setting, a token or a sign-in per project was what stood in the way. The price, a sign-in shared by sessions that could spoil it, is bounded by the list of hosts and by a check of whose account it is. |
| 94 | The master's service is `talixio-fleet`, and `fleet-update` can be told which version, with which checksum. | It shared its name with another Talixio program's service, so one machine could not have both. A tool that manages a fleet of machines must be the only one to decide, and keep the way back and the wait for work in progress. |
| 96 | A session that changed a page and opened no browser gets one more turn. | Told at the start, Claude Code still handed over a broken page and said that it had not opened it; a check is not forgotten. |
| 97 | The repositories of the code sessions are chosen from the assistant, and kept apart from the operator's list. | A terminal should not be needed to open one. A person's choice adds lines and never edits the operator's: any line of theirs that refuses a repository wins, by its address, its number, its account or its token. |
| 98 | The master tells the model inventory which public libraries it is made of. | A flaw is often published after a version was built; one list then shows what to update in every tool, and only the inventory asks the public base. |
| 99 | A git token is given from the assistant, in a masked field, and kept by the master. | The person should not need a terminal for it, and a conversation keeps what is written in it. The assistant passes it on without writing it down; a forge the master does not know is refused, so that a request cannot choose where a token goes. |
| 101 | A version installs itself the night after it is announced, and the master's own page has the button. | A day counted again from each new version put everything off for good when several came out a day. At night nobody is cut, and eight hours leave time to see a version nobody published. |
| 102 | One image for every session, with the usual languages (Rust included), and a `tools.sh setup` of the project for the rest. | An image per family of tools multiplies what is built, stored and kept up to date; the layers of one are shared, and a tool nobody starts costs disk only. What one project needs is known by its repository, so it is versioned there. No cache is kept between containers: it would carry a misled session's work into the next. |
| 103 | Untrusted code runs in the session's own container, as a second account without any network. | A second container would need something with Docker's rights that sessions can ask, on the machine or in the master: a larger surface than what it protects. Docker's filter refuses a sandbox inside, and lifting it exposes the kernel. Both walls share that kernel anyway. |
| 104 | The master moves the open sessions nobody uses to the new image, at night, by stopping and starting them again. | Claude Code then changes version without a gesture, and only to one the image was built and rehearsed with. Updating itself inside the container would need one more host and a program the session could change. A session at work, or waiting for an answer, is never cut. |
| 105 | An open session decides by itself on its own branch, and asks only for what changes the goal, cannot be undone or leaves that branch. | A person reviews the branch before it is merged: an agreement before each commit protects nothing more, and costs them their day. No right is added; a stricter brief is still followed. |
| 106 | A session writes the title and the text of its pull request in a file and reads the state of its checks in another; root talks to the forge. | A command-line client of the forge would put a token in the session, with more rights than one branch. The words are made harmless before they are posted under root's token, and are left alone once a person changed them. |
| 107 | The fleet merges the pull request an open session asks for, on the projects where a person allowed it. | The owner asked for it. The session only asks: root compares the files, the forge says what passed, on the exact commit, and the order carries that commit. What would let a session decide of its own checks (`held.js`), or change what agents are told, stays a person's. A choice goes with the repository's address and number; a refusal holds at once in the open sessions. Off by default, since a merge publishes in some repositories. |
| 108 | The sessions' image is a Debian 13. | A project's tests need PHP 8.4, a recent git and `curl`. The distribution brings them, without one more package source to trust. |
| 40, 41 | Signed static pack repository; `pack tui` is only a front end to the `pack` commands. | Distribution without server-side code and without trusting the host. |

## 8. Security reviews

Every new surface (tool, link message, API route, deployment mode) goes through a dedicated
security review by a reviewer independent of the author of the change, by reading and, where
possible, by reproducing attacks. Sixteen passes have been made so far. Confirmed findings are
fixed and, where practical, replayed as tests (`tests/security.rs` and others). Severities are the
reviewer's.

| Pass | Surface | Findings | Outcome |
|---|---|---|---|
| 1 | Whole code base: capabilities, link, isolation | 17: 1 critical, 6 high, 7 medium, 3 low | All fixed; 2 items open |
| 2 | ssh and Docker deployment, TLS | 10: 2 high, 3 medium, 5 low | All fixed; 2 clean-up gaps open |
| 3 | Web UI, `/api/models`, `/api/roles`, role directory | 10: 1 high, 3 medium, 6 low | All fixed |
| 4 | Service models and image reading | 9: 1 high, 1 medium, 6 low, 1 info | 8 fixed, 1 partly |
| 5 | Provider connection from the UI, key storage, OAuth | 8: 2 medium, 4 low, 2 info | 6 fixed, 1 partly, 1 accepted |
| 6 | Service installation, Docker image, release and install scripts | 8: 3 medium, 5 low | 5 fixed, 3 partly |
| 7 | Master's model set from the UI | 6: 1 medium, 2 medium-low, 3 low | All fixed |
| 8 | Claude subscription connector, bridge, `/bridge` | 12: 1 medium-high, 3 medium, 2 medium-low, 6 low | 11 fixed, 1 noted as a limit |
| 9 | Scheduled tasks, `make_dir`, `list_provider_models`, `catalog check`, example scripts | 14: 3 medium, 8 low, 3 info | 11 fixed, 3 noted as limits |
| 10 | Agent browser script, image and syscall filter | 11: 2 high, 4 medium, 4 low, 1 info | 9 fixed (1 partly), 2 noted as limits |
| 11 | Containerised master and sibling containers | 7: 2 medium, 4 low, 1 info | 4 fixed, 1 accepted, 2 noted |
| 12 | Packs | 14: 1 high, 4 medium, 1 low-medium, 7 low, 1 info | 12 fixed, 2 noted as limits |
| 13 | Dedicated account installation | 12: 1 high, 3 medium, 5 low, 3 info | 10 fixed, 2 noted |
| 14 | Signed pack repository | 12: 1 high, 3 medium, 7 low, 1 info | 11 fixed, 1 noted |
| 15 | Pack TUI | 12: 2 high, 4 medium, 6 low | Fixed except 2 noted items |
| 16 | `audit` pack: `fetch-repo`, `repo-git`, `repo-map`, `new-report` | 9: 2 critical, 1 high, 2 medium, 3 low, 1 info | 8 fixed, 1 partly (no clone size quota) |
| 17 | Secrets for commands: vault, link messages, API, redaction | 9: 2 medium, 5 low, 2 info | 8 fixed, 1 noted (environment of a running command readable by same-account agents) |
| 18 | `check-report` (audit pack) and the refusal messages shown to agents | 9: 2 medium, 6 low, 1 info | 9 fixed |
| 19 | `build-report` (audit pack): parts assembled into Markdown and a standalone HTML page | 7: 1 medium, 5 low, 1 info | 6 fixed, 1 noted |
| 20 | `notify` pack: `send-mail` and `send-webhook` | 8: 2 medium, 3 low, 3 info | 7 fixed, 1 noted (check-then-open race common to `{read}` commands) |
| 21 | `docker` pack (`build-image`), targets with `packs`, per-command time limit | 8: 1 medium, 5 low, 2 info | 7 fixed, 1 noted (a pack's Dockerfile is not re-fingerprinted at use); egress of agent containers is not restricted |
| 22 | `task` pack (`build-task`, `run-task`), files of a role (`role_file`), commands of another pack | 12: 2 high, 5 medium, 4 low, 1 info | 9 fixed (containers and keys left by a killed run; a directory argument holding a forbidden directory, fixed for every command; copy back through links; builder directive bypass; silent fall-back to the master's Docker; shared image names across network kinds); 3 stated as inherent to a free Dockerfile (a build reads every image and loopback service of its Docker machine, unbounded build and volume size) |
| 23 | `workshop` pack (`check-pack`, `submit-pack`, `rule-pack`, `list-shelf`, three roles) | 9: 1 high, 2 medium, 5 low, 1 info | fixed: a pack could choose its own identifier through its description (`pack show` now indents it); name of an existing pack; acceptance guarded by the review's content; strict reading of the shelf. Stated as inherent: what the shelf says is written by agents, so only the operator's own reading on a copy out of their reach counts |
| 25 | `GET /api/catalogue`, the shelf reader and the new pages | 5: 2 medium, 3 low | 5 fixed (one reading of the shelf could cost tens of megabytes and walk an unbounded directory: names looked at, entries and review text are bounded, a reading is kept ten seconds, and the page says when something is left out; the page stated as fact what an agent's status file claims: it now says that nothing was checked and that nothing on the shelf is in service; a folder swapped for a link during the reading, and a review with a second name elsewhere, are no longer shown) |
| 24 | Files taken by a parent from its child over the link (`fetch_from_agent`, `file_list`, `file_read`) | 9: 2 medium, 4 low, 3 info | 8 fixed (a link planted below the destination during a transfer made the parent write beside it: every level and file must now be exactly at its own name, created by the transfer; a child answering a byte at a time could hold its parent: whole pieces only and a deadline on the whole transfer; child-chosen names no longer appear in errors and a child's refusal is quoted as another agent's words; new files only, by exclusive creation; a reserved directory is no longer walked; links and files with several names are not sent; a read must follow a listing, which the child journals); 1 noted: this opens a path for bytes that only carried model-reported text before |
| 29 | Team factory: `propose_team`, `review_team`, `team_view`, `/api/teams`, team roles applied at run time (by the author; an independent pass is still due) | 8: 2 high, 3 medium, 2 low, 1 info | 7 fixed (a deep branch could claim the reviewer role: only a direct child the master created with it counts), 1 noted (children keep the team roles they received at creation) |
| 31 | Role ledger, drills, A/B trials of team roles (by the author; an independent pass is still due) | 6: 3 medium, 2 low, 1 info | 5 fixed or bounded, 1 noted (figures come from each branch's journal and tokens) |
| 30 | `debian` pack: `debian-look`, `debian-discover`, `debian-simulate`, `debian-run` (by the author) | 7: 3 high, 3 medium, 1 residual | 6 fixed, 1 noted (an approved command acts with the account's rights, journal included) |
| 33 | Second look at passes 29 to 31 (team factory, `debian` pack, audit of the audit) | 4: 1 medium, 1 low, 1 info, 1 residual | 2 fixed (secret values hidden in what `debian-look` shows; no run of spaces and at most 500 characters in a `debian-run` command), 2 accepted or noted |
| 39 | `park` pack and the doors it goes through (by the author, over real `sshd` and talixio-cli's real API; an independent pass is still due) | 7: 1 high, 3 medium, 2 low, 1 residual | 5 fixed (the jump key could also open a listening port with `ssh -R`), 2 noted (one key for a park's machines; a machine reaches the internet) |
| 40 | live sessions of the `code` pack (by the author; reviewed in pass 42) | 6: 3 high, 1 medium, 2 low | 4 fixed; 2 residual, stated in the pack's guide (the session holds the person's full Claude sign-in; Docker's account on the sessions machine can read it) |
| 41 | questions and replies of code sessions through the agent board (by the author; reviewed in pass 42) | 6: 1 high, 2 medium, 2 low, 1 residual | 5 fixed or bounded by design; 1 residual (whoever may answer on the board steers the session, within a session's rights) |
| 42 | Independent review of the code sessions, and what was left of passes 36 and 38 | 9: 4 medium, 3 low, 2 noted | 7 fixed (a gated command's secret needs the approval the master saw; a session cannot outlive its time limit nor push a changed CI file; no file of the service account read by root) |
| 43 | Messages between agents, delivered files, `debian-propose` and `debian-apply` (by the author; reviewed in pass 44) | 10: 3 high, 5 medium, 1 info, 1 residual | 8 fixed by design and tested; 2 noted |
| 44 | Independent review of pass 43 and of the `debian` pack | 5: 3 medium, 2 low | 4 fixed and tested; 1 noted (the pack's reading commands hold the same key as `debian-run`; a key limited to reading is still to come) |
| 45 | The harness and the bench (by the author, then reviewed by another session before release) | 5: 1 high, 1 medium, 2 low, 1 residual | 4 fixed or bounded; 1 residual (the bench runs Python that models write: a disposable container is required) |
| 48 | What the first real coding trials showed (by the author, then reviewed by another session before release) | 5: 3 medium, 2 low | 4 fixed and tested (rights written beside `capabilities` are read there and bounded like the others; a step the model refuses twice leaves the conversation); 1 noted (a call made again after a cut connection may be billed twice) |
| 49 | Updates without a terminal: `POST /api/update`, `fleet-auto.sh`, the systemd units (by the author, then reviewed by another session before release) | 15: 3 high, 7 medium, 4 low, 1 info | 14 fixed and tested (the request is an empty file nobody reads, handled under the master's own account; checksum before apt; a failed or undone version is not retried by itself); 1 noted. Residual: releases are not signed |
| 50 | The day's notice of automatic updates: `POST /api/update/hold`, the announced checksum (by the author, then reviewed by another session) | 9: 1 high, 5 medium, 3 low | fixed and tested: the date GitHub gives is not believed; a file replaced after the announcement, or between the look and the download, is not installed; the stop is taken before anything that may fail, and wins over a request made at the same time. Residual: a notice nobody reads; a stolen GitHub account together with an agent that writes as the master's account, which can press the button |
| 51 | The browser in the code image, and the end of a budget (by the author, then reviewed by another session) | 9: 3 medium, 5 low, 1 info | 8 fixed or bounded (the browser has the rights and the network of the account that already runs the project's code; the notice carries the agent's own mark, now taken out of whatever a tool returns; it comes while the last calls still fit); 1 noted (more packages to follow in the image) |
| 52 | Companions, replies typed into a live session, one git token per project or forge (by the author) | 8: 2 high, 4 medium, 2 low | 6 fixed by design and tested; 2 residual, stated in the pack's guide (notes a misled session wrote are read by the next one; the person's full sign-in stays in an open container for days) |
| 53 | One Claude sign-in for every open session, a whole account in one line, sessions opened and stopped through the API (by the author, then reviewed by another session, which replayed the attacks) | 16: 4 high, 8 medium, 3 low, 1 info | 13 fixed and tested (whose sign-in it is, asked from Claude's server before and during a session, against an account noted out of the sessions' reach; a client's repository known by the forge's number for it; what was asked is never shown on a repository that is not private; four fixed commands, checked arguments, scopes); 3 residual, stated in the pack's guide (a misled session holds a sign-in that all the others share; a client's repository that nobody wrote down would be opened; package registries also take publications) |
| 54 | The service renamed on an installed master, and `fleet-update --to`, `--sha256`, `--when-idle` (by the author, then reviewed by another session) | 7: 1 high, 4 medium, 2 low | fixed and tested (another program's unit is never stopped, removed or overwritten; never two masters, whenever the update stops; only the checksum asked for is installed; an older version is not installed this way; the person's own settings follow the service). Residual: a package older than 0.72.0 installed by hand over this one runs a second master until the next update or removal |
| 55 | `POST /api/update/check` (by the author) | 3 low | fixed and tested: it goes through the hourly look, so it installs nothing more; five minutes apart, so that it uses up neither systemd's starts nor GitHub's questions; a date in the future does not close it |
| 56 | The turn added for a page nobody opened (by the author) | 4: 1 medium, 2 low, 1 info | 3 bounded (root reads the changed files in its own copy, without running anything of the project; ten cleaned names; one turn per session); 1 noted (the browser's note is a hint, no right depends on it) |
| 62 | Updates at night, the button on the master's page, publication on merge (by the author, then reviewed by another session) | 7: 2 medium, 3 low, 2 info | 5 fixed and tested (a newer version neither shortens the wait of its own file nor starts again the one announced; one withdrawn from GitHub is forgotten; only a merge into the published branch publishes; the night avoids the hour that the change of clocks removes; the page shows and stops the version that is coming, not the latest one); 1 residual (eight hours of notice instead of a day: `FLEET_NOTICE_S` gives the day back) |

Findings knowingly left open:

- **Machines of a park share a key and the host's kernel.** Two missions using one park can reach each other's machines, and
  a kernel flaw would lead out of an unprivileged container (pass 39). One park per team, on a host that carries nothing
  precious.
- **Files leave a remote machine as they are.** A parent whose model is misled can pull, byte
  for byte and up to 64 MiB a call, anything its child's agent may read, including from an ssh
  target; before, only text reported by the child's model came up. No right is exceeded, but
  grant a remote agent read access only to what may leave its machine (pass 24).
- **Accepted risks.** A containerised master given the Docker socket passes that access to
  everything it starts (pass 11). OAuth relies on PKCE alone, without a `state` parameter (pass
  5). Four routes read the request body (2 MB at most) before checking the token (pass 5). The
  `local` provider is a port any local process could occupy; it is never made the master's model
  automatically (passes 5, 7).
- **Link.** A peer that drips a frame slowly to appear alive is not detected; link and API share
  one listener (pass 1). The handshake carries no version (pass 11).
- **Deployment clean-up.** The remote log of a child that dies at start is not retrieved;
  databases of grandchildren created on a target are not removed (pass 2).
- **Accounting.** Tokens of a failed or abandoned `claude` turn are not counted (pass 8).
- **Packs.** Files next to a pack script are re-verified only at master start (pass 12). A
  repository host can withhold an update or, at first installation, serve an older signed index;
  pinning identifiers in `[packs]` counters this. Keys are revoked only by a new executable.
  `pack publish --out` follows a link and is not atomic; as root, `pack install --from` reads the
  source by path (passes 13, 14).
- **Service and supply chain.** `PrivateTmp`, `ProtectHome` and `ProtectSystem=strict` are not
  evaluated on a real systemd (pass 13). Build actions and base images are referenced by tag, not
  digest (passes 6, 10).
- **Audit pack.** No quota on the total size of a clone (time, memory and single-file limits
  only). `fetch-repo` reaches any public-looking https host the agent names; a token is offered
  only to the address prefix the operator bound it to (pass 16).
- **Secrets.** While a command runs, its secret is in the environment of that process and of
  what it starts: an agent of the same account that can read `/proc` could read it there. A
  compromised agent process that may create agents can obtain what its own descendants could
  obtain. A docker target driving a remote daemon counts as local. Behind a proxy, commands
  cannot reach the network (their environment is emptied, proxy settings included) (pass 17).
- **Other.** Third-party scripts on a page read by the example browser script can send what they
  see to any public name (pass 10). A scheduled task survives a change of API token (pass 9).
  The pack TUI does not restore the terminal on SIGTERM or SIGHUP (pass 15).

## 9. Known limitations and open questions

**Isolation**

- Isolation between agents under one account is enforced by the program, not yet by the operating
  system. A granted command runs with all the rights of the agent's account and can read or write
  outside the granted directories. Until OS-level confinement exists (dedicated users, Landlock,
  seccomp), grant only narrowly written commands, never an interpreter, and run the master under
  the dedicated account or in a container. The gap between checking a path and opening it is
  narrowed, not closed.
- On an ssh target the ceiling is enforced by the agent itself; the real boundary is the remote
  account, which should be dedicated and unprivileged. The master's account holds the ssh key.
- An agent container keeps network access: it must reach the master, and can reach whatever else
  the host network allows. What an agent sends to a service model leaves the tree.
- Keys are stored in clear on the master's disk, readable by its account only; no encrypted vault.

**Not yet exercised in real conditions**

- ssh deployment on a real host (tested with a substitute `ssh`).
- The service under a real systemd, launchd or Windows, and a real Windows or macOS workstation
  (continuous integration builds and tests on all three systems).
- A pack repository served over HTTPS, and rootless Docker.
- Service models (speech, image, embeddings, forecast, decision) with a real provider.

**Functional gaps**

- No official pack repository yet: the signing key (`TRUSTED_KEYS` is empty) and the address are
  undecided. Available today: the embedded pack, local packs, and repositories whose publisher's
  public key the operator holds.
- A remote target must share the master's CPU architecture, and an ssh target must be POSIX.
- No human approval step for sensitive actions, and no conversation compaction: a long mission
  can outgrow the model's context window.
- Budgets are in tokens and calls, not money. An agent does not see its remaining budget, and the
  sum of budgets a parent hands out is not capped by what it has left.
- Ordinary agents and conversations are not restored after a master restart; agents cannot yet
  query the role directory.
- The web interface is available in English and French; server-side messages (journal entries,
  API errors, CLI output, release notes) are in French for now.

**Open questions**

- Who publishes the official pack repository and where its signing key is kept.
- Which OS confinement mechanism to adopt first, and whether a containerised master should move
  into a virtual machine rather than hold the Docker socket.
- An encrypted store for the master's keys, possibly under another account than the agents.
- A per-machine host agent that runs as a service and starts the other agents there.
