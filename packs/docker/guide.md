# Pack "docker": images built by the master

Some packs need tools the master's own container does not have (git, python, a browser). Such a
pack brings a `Dockerfile` that installs them. This pack gives the master one command,
`build-image <pack>`, and one role, `docker/builder`, to turn that Dockerfile into an image named
`talixio-pack-<pack>`. A `docker` target of the configuration then starts agents in it.

## What you do, once

1. Install this pack and the packs that bring a Dockerfile (`audit`, `notify`).
2. Start the master with access to Docker: `TALIXIO_DOCKER=1 ./tools.sh up claude`. Whoever
   takes the master over then commands Docker, hence this machine: read the warning it prints.
3. Declare a target per image in the configuration (see `examples/audit/talixio.docker.toml`):
   `image = "talixio-pack-audit"`, `agent_in_image = true`, `packs = ["audit", "notify"]`.

## What the master does

It creates a `docker/builder` agent with the mission "build the image of pack audit". The agent
runs `build-image audit`; the first build downloads the base image and installs the tools
(minutes), later ones reuse what is there (seconds): the tools stay at the versions of the
first build. To refresh them, remove the image and the build cache yourself
(`docker image rm talixio-pack-audit`, `docker builder prune`) and let the master build again.
Build again after you update the master or
reinstall a pack: the image holds a copy of the agent and of the packs, and an agent refuses a
command whose file is not the one the master installed, and the master refuses to start an agent
in an image built for another version.

## What goes into an image

The pack's Dockerfile as you installed it, then, added by the command: the agent's executable,
every installed pack under `/packs` (so the master's `packs_dir` must be `/packs`, as with
tools.sh), and the account agents run under (65532, the master's own number in its container).
Every installed pack goes into every image: whatever runs in such a container can read them all. No agent can write or change a Dockerfile; a build runs what the Dockerfile says, as
root in a build container, with network access. Install only packs whose Dockerfile you have read
(`talixio-agent pack show <pack> --file Dockerfile`).
