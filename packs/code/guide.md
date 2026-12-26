# Development by Claude Code sessions: the "code" pack

The cluster starts Claude Code sessions, each in a disposable container, on projects you list.
A session clones the project, works on a new branch `fleet/<topic>-<date>`, and pushes that
branch. **Merging, tagging and deploying stay yours.** One role, `code/lead`, splits an
objective into sessions, follows them and reports the branches to review. Another, `code/worker`, codes itself
with the model you give it, without Claude Code ("An agent that codes itself", below).

## What holds it

- **The branch is the only way out.** Claude Code runs as an account without rights inside the
  container. The git token is in a file only root reads there; Claude Code never sees it and
  cannot push. When Claude Code ends, the session script (root, outside the model's reach)
  commits what was left and pushes `HEAD:refs/heads/fleet/…`, never forced, never another ref.
- **The real barrier is on the git server.** Protect the main branch (no direct push, review
  required) and give a token that can push branches only, one token per repository if your
  forge allows it. Then a session that went wrong costs one branch to delete.
- **The subscription is shared.** `CODE_MAX_PARALLEL` (2 by default, 16 at most) caps the sessions
  running at once on the chosen Docker; `CODE_MAX_MINUTES` (120 by default, 480 at most) caps
  each one. A session's own output gives its cost equivalent; the assistant keeps the quotas.
- **Claude Code's token is in the container**: Claude Code needs it, so the model could read it.
  It is a token of your subscription, not of a project: use the Docker of a machine that holds
  nothing else (the i3, or a VM), never the master's own.
- **The network is open** in a session (packages, tests, the forge, Anthropic), unless you give a list of
  hosts: `CODE_EGRESS_HOSTS`, below.
- **The CI files stay yours.** The forge runs them with the project's secrets as soon as a branch arrives. A session's
  changes to them (`.github/workflows`, `.gitlab-ci.yml` and the like) are put back in a last commit before
  the push; they stay readable in the commit below, and the result says so. The project rule `ci` lets them through. The scripts
  that your CI already calls are not covered: see step 2.
- The image is a Debian 13: it holds node, Python 3.13, PHP 8.4, git 2.47, curl, Rust, PostgreSQL 17 and Chromium (through Playwright), so that whoever codes can run a project's tests and
  open its pages. The browser runs as the account without rights, without its own sandbox (the container is the sandbox),
  and goes out no further than that account does. Without `CODE_EGRESS_HOSTS`, a page from outside opened in it could send
  requests to the network of the sessions machine: coders are told to open only pages served in the container, and the list is
  what holds it. Chromium calls its maker when it starts: with the list, that shows as refused. The image takes about 2.5 GB on the sessions machine,
  once: the containers share it.
- **A project prepares its own container.** When the repository has a `tools.sh` at its root with a command `setup`, every session
  runs `bash tools.sh setup` before Claude Code starts: each container is new, and holds what the image holds and nothing else. Write
  it so that it checks what is there, installs the rest without root (npm, pip in a venv, cargo, a file in `~/.local/bin`), and can be
  run again; `TALIXIO_SESSION=1` tells it where it runs. It has fifteen minutes, which the session's own minutes do not count.
  When it fails the session starts all the same, and Claude Code is told where its output is. Nobody read it before it runs, so it
  gets less than Claude Code: no git token, and the Claude sign-in, Claude Code's settings and a companion's notes are closed to it. Its
  `~` is a folder of its own, whose content is found in Claude Code's afterwards. A server it starts is ended before Claude Code begins.
  Its network is the session's: without `CODE_EGRESS_HOSTS` a session that is not live has it open, the sessions machine's
  network included. A misled session can change this file, and the next session on that branch runs it: read it when you
  review a branch. What it leaves in the tree must be in `.gitignore`: the session commits the rest at its end.
  A system package needs root: it goes in the pack's Dockerfile. An agent's `code-try` does not run it.
- Rust: `stable` in a `rust-toolchain.toml` is the image's version; another one is downloaded (`static.rust-lang.org`), again at each
  container. A `target` folder grows to tens of GB: `CARGO_INCREMENTAL=0`, `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0`
  divided one project's by nearly ten. One heavy session at a time on a small machine.
- `bubblewrap` and the sandbox of Claude Code do not work in a session, and are not in the image: Docker refuses a container
  what they are made of. Opening it would weaken the wall between the session and the machine.
- **Code nobody trusts yet** (a project under audit, an unknown package) is run with `run-apart <folder> <script file>`: a copy of
  the folder, a second account that reaches no network at all, not even the container's own, and that can read nothing of Claude
  Code's: sign-in, settings, notes, project. Ten minutes at most, one run at a time, 1 GB of files; the end of what it printed comes back, the rest is
  thrown away. A session with a list of hosts has it (every live one does), and Claude Code is told to use it: that is
  advice, nothing forces it to. Tests that open a local server do not work there. Same container all the same: code that would
  break out of a container has the same wall in front of it, and it can still use up the session's memory, processors or disk.
- `postgres-start <database>…` starts a PostgreSQL 17 inside the container, without a password, that nothing outside reaches, and
  prints its address: for a project whose tests need a database. It is empty at each new container: the project's migrations fill it.
- A session that changed a page and never started the browser is sent back once to open it, after its work was pushed. It
  costs one more turn; not in a live session.
- Claude Code runs at a pinned version (the pack's Dockerfile), with managed settings it cannot
  change (no `git push`, no change of remotes, no reading of the session's private files). `git push` is closed because the session
  pushes the branch itself: nothing is refused to you by it.
- An open session decides by itself on its branch: it changes, tests, commits and goes on, and its branch and draft pull request leave after each
  answer. It asks when the answer changes what you want, cannot be undone or reaches beyond its branch. To hold one tighter, say so in its
  brief or in a message ("show me before you commit"); to loosen it, say that too: your last word counts. What
  the brief says of secrets, untrusted code and data is only loosened by words written in the Claude app, never by a reply sent
  from the agent board, which the assistant may have written. This is a rule given to the model, not a lock.

## Merges

On a project where you allowed it, an open session asks for the merge of its own pull request (`~/live/merge`, the commit), and the
fleet does it, with the git token the session never holds. Off everywhere at first. Allow it from the assistant, repository by repository, or
with the rule `merge` in `CODE_PROJECTS`; `merge=off` there wins over any choice, and a client's project never has it.

- Checked by the fleet at the forge, not by the model: the open pull request of this very branch and commit, every check of that commit
  passed (twice, a minute apart) and at least one there, those that the project's own branch runs among them, no conflict, no review that
  asks for changes, nothing more asked by the repository's rules (a protected branch). A project without CI is never merged. A commit
  that tells the CI to skip it, or a pull request somebody made a draft again, is not either.
- Left to you: the CI files, what they name, what those scripts start in turn, `Makefile` and its like, the scripts of `package.json`;
  who reviews (`CODEOWNERS`), the agents' rules (`CLAUDE.md`, `AGENTS.md`, `.claude/`…), what runs at an installation or in the next session
  (`tools.sh`, `.husky/`, `.npmrc`…), where it is deployed, and a file that may hold a secret. In doubt, a file is left to you.
- Your yes is for one repository, by its address and its number: not for another of that name. Closing the repository, or giving it to a
  client, takes it away. Your no holds at once in the sessions that are open; the assistant says so when one could not be told. A session
  that was just being started at that moment keeps what it read: look at it again a minute later. A change in `CODE_PROJECTS` itself holds
  for the next sessions.
- It cannot be allowed for the fleet's own repository: what is merged there installs itself on the master, these very checks included.
- It is a merge commit. The board says each one, with its address; the button Revert of that page undoes it, or ask the session.
- What it does not see: a test the work itself made weaker, its settings (`conftest.py`, `build.rs`) or a dependency it changed; a module
  that a script of the CI imports, or a script two steps away from what the CI names. Do not allow it where a merge deploys or publishes by itself, unless you want that.
- The token needs to write to the target branch ("Contents" and "Pull requests: write" on GitHub; on GitLab, a role allowed to merge there).

## Set it up

1. On a machine for sessions (Docker installed, nothing else of value): an account that may use
   Docker, and its ssh key.
2. A git token that can push branches of the projects, and protected main branches. Leave out the
   "Workflows" permission, and give no Actions secrets to `fleet/*` branches or their pull requests:
   CI runs what the session wrote, with those secrets and outside the session's network list.
3. A Claude Code token: `claude setup-token` on your own machine.
4. Install the pack (`talixio-agent pack install code`), restart the master.
5. On the master, page "Secrets", for the commands `code/code-start` (all three secrets) and
   `code/code-image`, `code/code-status`, `code/code-wait`, `code/code-result` (the first only):
   - `CODE_SSH_KEY`: the private key, base64 on one line (or `this-machine` for trials on the
     master's own Docker), with `CODE_SSH_HOST` (`user@host[:port]`) and `CODE_SSH_HOSTKEY`
     (`ssh-ed25519 AAAA…` from `ssh-keyscan`). A machine the master cannot reach directly (a container behind its
     Proxmox host) is reached through that host: `CODE_SSH_HOST=fleet@10.10.20.10,fleet-jump@proxmox.example.org`
     and `CODE_SSH_HOSTKEY=<its key>,<the host's key>` (`scripts/setup/fleet-jump-host.sh` makes that account,
     which can open ssh to that machine and nothing else).
   - `CODE_GIT_TOKEN`, `CODE_CLAUDE_TOKEN`. With projects on several forges, or one token per project, `CODE_GIT_TOKEN` is a
     list: `github.com=<token>;gitlab.com=<token>;cards=<token>`. A project's own token comes first, then its forge's; a
     forge never receives another one's. On GitLab: a project access token, role Developer, scopes `api` and `write_repository`.
   - Settings: `CODE_PROJECTS` (`name=https://github.com/owner/repo;other=https://…`),
     `CODE_MAX_PARALLEL`, `CODE_MAX_MINUTES`. Each session has 4 GiB of memory and 2 CPUs.
     Each project may carry rules after its address, separated by `|`:
     `client` (a client's repository: `code-start` refuses it, because its code would go through your own
     Claude subscription), `client=claude` (the same, and you let it through: check first what your contract
     with that client says; the session's brief then starts with the rule to keep its code and
     data inside the repository, which the agent's brief cannot remove, and `code/lead` keeps it out of other
     projects' briefs), `ask=N` or `ask=off` (see "Answer a session" below), `europe` (the owner's rule that this code stays in Europe: `code-start`
     refuses it, since Claude Code runs at Anthropic, outside Europe), `worker` (the cluster's own agents may code on it: see "An agent that codes itself" below), `live` or `live=N` (see "Talk to a session" below), `max=N` (sessions at once on
     this project), `pr=draft|ready|off` (overrides `CODE_OPEN_PR`), `gitlab` (a self-hosted
     GitLab: merge requests instead of pull requests; `gitlab.com` is recognised alone), `ci` (its sessions may change the files that drive the CI), `base=<branch>` (the branch its work starts from and is merged into, when it is not the default one), `companion` (see "Sessions that stay open" below), `merge` or `merge=off` (see "Merges" below), `email=you@example.com` (the address of the sessions' commits, so that the forge ties them to that account; the name stays Talixio Fleet, the default address fleet@talixio.invalid). Example:
     `site=https://github.com/me/site;acme=https://gitlab.com/me/acme|client=claude|max=1|pr=draft`.
     `code-status` without an id lists the projects and their rules.
   - Optional: `CODE_BOARD_URL` (the assistant's https address) and `CODE_BOARD_TOKEN` (a token
     of its agent board, from Pilotage → Agents → Connect a machine): each session then shows on
     the assistant's board and burndown, with its brief, its result and its branch. The script
     posts these as root; Claude Code never sees that token. While it works, the board also shows the tool in use, with
     its command, file name or address (300 characters at most), never a file's content.
   - Optional: `CODE_OPEN_PR` (`draft` or `ready`, GitHub addresses only): after the push, the script
     opens the branch's pull request, or finds the one already open, with the same git token (which
     then needs "pull requests: write"). It merges only where you allowed it (see "Merges"). The result ends with `pull request: <url>`. On a private repository it
     holds what was asked and what the session answered; on any other, only the branch's name. A session that writes
     `~/pull-request.md` (the title on the first line, then the text) gives the words itself, on any repository, and they follow
     that file until a person changes them. Nothing in them acts on the forge: no command, no mention, no image.
     An open session reads in `~/live/checks` which checks of its last push passed or failed, by name, never their logs: on a
     private GitHub repository the token then needs "Actions: read".
   - Optional: `CODE_EGRESS_HOSTS` restricts where a session may connect: a comma-separated list of
     `host`, `host:port` or `.domain` (every name under it), port 443 unless written, for example
     `registry.npmjs.org,.pypi.org,files.pythonhosted.org`. `api.anthropic.com` is always added.
     Claude Code's account then reaches nothing but the container's loopback; a proxy there, run by
     the session script, opens tunnels to those hosts only (package managers follow `HTTPS_PROXY`).
     The container gets `NET_ADMIN`, for its own network only. Without the list, the network is open.
     A session that needs a host you did not list says so in its result (`network: refused`).
     For a client's project, leave `github.com` and `codeload.github.com` out of the list: with them,
     a misled session could push the client's code to any repository with a token it was handed.
     Root clones and pushes outside the proxy, so the session does not need them.
   Give them to the role `code/lead` (and the master if it should start sessions itself).
6. Have the master run `code-image` once per release of the pack.

## Answer a session from the assistant's board

With `CODE_BOARD_URL` and `CODE_BOARD_TOKEN`, a session can ask you something instead of guessing. It shows in
Pilotage → Agents, under "Needs you", with its question; you answer there, or the assistant does within the limits you gave
it. The session reads the answer within seconds and goes on, with everything it had in mind.

- Before it waits, its commits are pushed: nothing is lost if you do not answer. After 30 minutes it ends; its branch can
  be continued later. The rule `ask=N` on the project changes that wait (1 to 120 minutes), `ask=off` removes the questions.
- The wait counts in `CODE_MAX_MINUTES`, and keeps the session's place under `CODE_MAX_PARALLEL`.
- A message you send while it works is read at the end of its turn.
- "Stop" on the board stops it, within about fifteen seconds while it works; what it had done is pushed.
- An answer has the weight of the brief: whoever holds your assistant's account can steer the session, within what a
  session may do. It cannot merge, nor push another branch.
- Live sessions (below) have it too, without that wait: they stay open anyway.

## Talk to a session: live sessions

A session normally works alone from its brief. A **live** one is Claude Code opened with
[Remote Control](https://code.claude.com/docs/en/remote-control): you see it in the Claude app (tab
Code) or at claude.ai/code under the name `Fleet: <project>, <topic>-<date>`, read what it does, and
write to it, from your phone too. The rest does not change: a disposable container, the branch
pushed at the end by the script, merging yours.

1. Sign Claude Code in once, by hand, on the sessions machine, after `code-image`: `sudo bash fleet-live-login.sh`.
   One sign-in serves every live session of every project. Remote Control needs a real sign-in to a Claude
   subscription; the `claude setup-token` token cannot open it. Claude Code asks its own questions,
   you answer them once, and the sign-in stays in a Docker volume of that machine (`talixio-code-login`). The master
   never receives it. The script asks whether the account is yours, and notes it where no session can write: a session starts, and
   goes on, only while Claude's server says that the sign-in is that account's. It lasts a few weeks. A sign-in made for one project before version 21 of this pack is moved there by
   itself, the next time a live session starts and none holds it: stop that project's session, then start it again.
2. Give the project the rule `live` in `CODE_PROJECTS` (or `live=N`: minutes without a message after
   which the session ends, 30 by default, 499 at most). Live sessions always have a list of hosts: yours
   (`CODE_EGRESS_HOSTS`), the usual package registries and download hosts (npm, PyPI, crates.io and the versions of Rust, Packagist: `USUAL_HOSTS` in
   `project.sh`; for Go, list `proxy.golang.org`, which fetches whatever address it is given), and `platform.claude.com`, where the sign-in is renewed. Never `github.com`, `api.github.com` or another forge,
   where a session could write, unless you list them (Composer needs `api.github.com` for most packages).
3. Say it in the objective: "in a session I can follow and talk to". The lead then runs
   `code-start <project> <topic> <brief> live`; `code-status <id>` shows the session's address.

What it commits is pushed after each of its answers. It ends when you type `/exit` in it, after the silence above, or at
`CODE_MAX_MINUTES`; then the rest is pushed. With the assistant's board, each answer also shows in Pilotage → Agents: a reply
written there, by you or your assistant, is typed into the session as if you had written it in the app, and "Stop" ends it.
You can use one and the other in turn. While Claude waits for your answer to a question it asked with its question tool, only the last
limit counts.

What to know before you mark a project `live`:

- **The session holds your full Claude sign-in**, not the narrower token of ordinary sessions. A
  misled session could use it, or spoil it for all the others, since they share it: hence the list of hosts, your claude.ai
  connectors and messages between your sessions turned off, and never for a client's project. Keep
  `github.com` out of the list of hosts if the project does not need it.
- Whoever can use Docker on that machine can read the volume, and the master's ssh key can. If in
  doubt: `fleet-live-login.sh --forget`, then sign out Claude Code in your claude.ai account.
- The whole conversation is kept by Anthropic with your account, as for any Remote Control session.
- One live session at a time on a project marked `live`; ordinary sessions can run beside it. Several: the rule `companion`, below.
- It is your subscription, for your own work. A customer signs in with their own.
- After an update of the pack, a new question of Claude Code may hold a session's screen: it then stops
  after five minutes and says so; run `fleet-live-login.sh` again.

## Sessions that stay open

On a project marked `companion`, a live session stays open for days: you find it in the Claude app, and your assistant can question
it. Open as many as you want, several on one project: each has a name, its own branch `fleet/<name>`, its own conversation.
They replace containers of your own where Claude Code would run all day.

**Once, for everything**: the sign-in (step 1 above), and one line that opens your whole account:

    CODE_PROJECTS=mine=https://github.com/<you>/*|companion|pr=draft

Every repository that the git token of that forge can write to is then a project, under its own name, without a line for each.
A project that has its own line keeps that line's rules, `client` first of all: write the clients' repositories down. That
line holds when the forge gives the repository a new name; if the forge no longer shows a repository whose line says `client` or `europe`, nothing opens until you correct the line. `worker` is
refused on a whole account. A GitLab group or account is opened the same way (`https://gitlab.com/<group>/*`).

**Repository by repository, from the assistant**: Pilotage → Agents, "+ Git repository" lists every repository your git tokens reach,
GitHub and GitLab, and opens, closes or marks as a client's the one you choose. Nothing to write here: the master keeps those choices apart, and
running `fleet-secrets.sh` again does not lose them. A line above marked `client` or `europe` is only changed here. After you mark one, look again at the repositories
already open in that list: one opened earlier with the forge's token stays open, even if it is that client's too. A personal GitLab token given for one project
shows every repository of that account; opening one uses that token for it too. A repository that is missing from the list is one no
token reaches.

**The git tokens, from the assistant**: the same page, "Git access". A token is typed in a masked field, with your password; the master tries
it at its forge, keeps it in its state directory (`code-tokens.json`, readable by its account alone, as the other secrets), and only
says whose it is and until when. It takes the place of the one written here for that forge; removed there, this one serves again. A
project's own token stays that project's. Only GitHub, GitLab and the forges your `CODE_PROJECTS` names take one: for a new one, write one of
its repositories here first. Never write a token in a conversation. It goes wherever `CODE_GIT_TOKEN` goes: to every agent you allow that secret,
on another machine too, and in place of a narrower one you gave a single role. If the page says that the file of the git tokens cannot be read, the
tokens written here serve; correct or remove `code-tokens.json` on the master, then give the tokens again.

**Then, by asking**: "open a session on cards", "another one on cards, for the export, from the branch develop", "which
sessions are open?", "stop the export one". The assistant asks the master directly, without a model in between
(`/api/sessions`, `docs/DESIGN.md`); an agent has the same commands:

- `code-start <project> <name> <brief> live [<branch>]` opens it, on `fleet/<name>`, from that branch or the default one. The same
  name while it runs starts nothing: it answers with the session that is there. `code-status <id>` gives its address in the
  Claude app, about half a minute later.
- `code-status list` lists the open sessions; `code-repos` lists the projects, those of a whole account included.
- `code-stop <id>` ends one, and pushes what it has done first. `/exit` in the app and "Stop" on the board do too.

What to know:

- Work is pushed after each answer, on the session's own branch only. You review and merge, as for any session. It reads the
  project's other branches as they were when it started.
- It has no time limit and does not count in `CODE_MAX_PARALLEL`. As many may be open as the sessions machine has gigabytes of
  memory, less one (six gigabytes: five sessions). One that waits takes about 0.1 GB; one that installs and tests a real project
  took 1.7, and may take 4: on six gigabytes, plan for two or three at work at the same time.
- A restart of the machine ends them, and they do not start again by themselves. Ask for the same name again: a new container
  takes up the branch, the conversation and Claude Code's notes, and refreshes the other branches.
- Claude Code has the version of the image, and does not update itself. When the image changed, the master starts again at night the
  open sessions still on the old one, at 4 by its clock (`[sessions]` in its configuration: `renew_hour`, or `renew = false`):
  only those where nothing happened for two hours and that ask you nothing. The work is pushed, then a new container takes up the branch and the
  conversation, says so on the board, and waits for you without spending a turn. Lost: what was installed by hand (write it in `tools.sh setup`) and a
  command left running in the background. One that cannot start again is tried for two hours, then left closed, and the master says so. A session whose work the forge refused is left alone,
  and its container is kept until the operator removes it, even when you open the name again. A session opened before the version 30 of
  this pack is not found: stop it and open it again once.
- Kept between two containers, in a volume of that session: the last conversation and the notes (`*.md`). Everything else is
  thrown away: installed programs, files not committed, settings, hooks. What a misled session wrote in those notes is read by
  the next one of that name: `fleet-live-login.sh --forget <project>` removes them.
- It works alone in its container: PostgreSQL is there (`postgres-start`), no other service (Redis, Docker…) is.

**What one sign-in and one token for everything cost.** A session never sees the git token (root pushes for it), so a misled one
cannot reach another project's repository with it. It does hold the Claude sign-in: a misled session could spend your
subscription, read your other Claude Code conversations, and break the sign-in for every open session at once. It could also put
another account's sign-in in its place: open sessions then end within seconds and no other starts, until you run
`fleet-live-login.sh --forget`, then `fleet-live-login.sh`. The list of hosts makes a leak harder, it does not prevent one: a package
registry also takes publications, with a token someone planted in what the session reads.

A whole account often holds public repositories. The names of branches, the commits and the code pushed there are public at once. And the CI
of each repository you open runs on `fleet/*` branches with the secrets you give it: check that before you open it.

The machine itself is the place to protect: whoever becomes root there has the
sign-in and, while a session runs, a token that writes to all the repositories it covers. To lower that: a token limited to the
repositories you really work on (GitHub: fine-grained, contents and pull requests only), and protected main branches.

Tried with a real sign-in on a project without stakes (2026-12-25), one session at a time: messages from the app and from the
board, a stop, and the same conversation taken up again, at the same address. Several sessions on one sign-in were tried with a
real Docker and a stand-in for Claude Code, not yet with a real account.

## Go on with a session

A session ends when Claude Code ends; its branch stays. To go on (remarks after review, a person's
answer, a next step), start a session on that branch: `code-start <project> fleet/<topic>-<date>
<brief>`. It clones the branch, Claude Code reads the last commits and the new brief, and the
script pushes the branch again, as a fast-forward (never forced). Only one session works on a
branch at a time.

## An agent that codes itself

The role `code/worker` does one coding task with its own model (DeepSeek, Mistral, GLM…, the one its parent chose), in
the cluster's own loop: no Claude Code, no subscription, and its tokens count in the master's budgets.

1. Mark the project `worker` in `CODE_PROJECTS`. **Its files then go to that model's provider**: a project marked
   `client` or `europe` is refused, since a command cannot tell which model reads it.
   **Mark only projects that may read each other**: the agent can take any of them, and a file planted in one could
   talk its model into carrying another's code there. Give `CODE_EGRESS_HOSTS` too, without the forge's own address.
2. Give the secrets to the role `code/worker`: `CODE_SSH_KEY` for `code/code-status`, `code/code-take`,
   `code/code-try` and `code/code-send`, `CODE_GIT_TOKEN` for `code/code-take` and `code/code-send`
   (`fleet-secrets.sh` does it).
3. Ask for it: "in project demo, fix the rounding of totals, with a code/worker on the model mistral-5-flash".

What it does, and where:

- `code-take` clones the project in a container and brings plain files back to the agent's directory, on the master: no
  git folder, no token. Links and submodules stay out, and stay as they are in the project.
- `code-try` copies those files into a disposable container **without any secret** and runs the agent's script there
  (node, python3, PHP, PostgreSQL, git, and Chromium driven by Playwright; ten minutes at most), under the account without rights, with the network of a session
  (`CODE_EGRESS_HOSTS`). What it writes is thrown away.
- `code-send` clones again, lays the files over the commit they came from, and pushes one commit on
  `fleet/<topic>-<date>`, never forced, with the rules of a session: CI files put back, pull request if you asked for them.
- At most `CODE_MAX_PARALLEL` of these containers at once, apart from Claude Code sessions; the next one waits its turn.
- The brief, questions from the board and live sessions are for Claude Code sessions only.

## Use it

"Objective: add an export to CSV in project demo, tests included. One session." The master
creates a `code/lead` agent, which writes the brief, starts the session, follows it and reports
`fleet/csv-export-20261218-0930` with its commits. You review and merge.
