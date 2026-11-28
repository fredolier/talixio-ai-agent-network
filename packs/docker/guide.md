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
(minutes), later ones reuse what is there (seconds). Build again after you update the master or
reinstall a pack: the image holds a copy of the agent and of the packs, and an agent refuses a
command whose file is not the one the master installed.

## What goes into an image

The pack's Dockerfile as you installed it, then, added by the command: the agent's executable,
the installed packs under the same path as on the master, and an account without rights
(65532). No agent can write or change a Dockerfile; a build runs what the Dockerfile says, as
root in a build container, with network access. Install only packs whose Dockerfile you have read
(`talixio-agent pack show <pack> --file Dockerfile`).
