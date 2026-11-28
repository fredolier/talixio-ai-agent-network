# Pack "task": containers an agent makes for itself

With this pack an agent writes a Dockerfile, builds an image from it (`build-task`) and runs it
on a copy of one directory (`run-task`). You install nothing per task. Two roles, `task/worker`
and `task/worker-net`, hold both commands.

## What it lets a model do, and what holds it

- **A build runs code a model chose**, as root in a build container, with network access. That
  is the price of "no pack per task". A model misled by a page or a file can have anything
  downloaded and run during a build.
- **A run is closed**: a disposable container, read-only apart from its work directory and
  `/tmp`, no Linux capability, an account without rights (65532), bounded memory, processes
  and time, and **no network** unless you open it. No directory of any machine is mounted: one
  directory is copied in, and what the task leaves is copied back (200 MiB at most, plain files
  only).
- **An agent still runs nothing by itself**: it holds these two commands and no shell. What runs
  is what the image says, inside the container. No secret goes into a container.
- Images are named `talixio-task-<name>`: an agent cannot replace an image of another kind.

## Where: a Docker of its own (recommended)

Prepare one machine or virtual machine with Docker, and an account that may use it. Then, on the
master, "Secrets" page, add one secret for the command `task/build-task` and one for
`task/run-task`, for the roles you use:

- `TASK_SSH_KEY`: the private key, encoded on one line (`base64 -w0 < key`).
- `TASK_SSH_HOST`: `user@host` or `user@host:port`.
- `TASK_SSH_HOSTKEY`: the machine's public key, `ssh-ed25519 AAAA...` (from
  `ssh-keyscan -t ed25519 host`, without the host name). Another key is refused.
- `TASK_NETWORK` (run-task only): `open` to give the containers of that role the network.
  Leave it out for `task/worker`; set it for `task/worker-net` if you want one.
- `TASK_MEMORY` (run-task only): for example `4g`. 2 GiB without it.

The master then needs the `docker` and `ssh` commands and nothing else: do not give it the
Docker socket of its own machine (start it without `TALIXIO_DOCKER=1`). Whatever goes wrong in
a build or a run happens on that other machine: keep nothing else there.

## Where: the master's own Docker (trials)

Without a key, the commands use the Docker the master was given (`TALIXIO_DOCKER=1`). Builds
then run on the machine that holds the master, its keys and your data, and whoever takes the
master over commands that machine. Runs never get the network in this mode.

## A task prepared in advance

A role of another pack may use these commands and come with files: its Dockerfile, its
configuration. The agent of that role copies them into its directory with `role_file`, then
builds and runs. In that pack's `pack.toml`:

```toml
[[role]]
name = "converter"
description = "Converts documents in its container."
instructions = "Copy your Dockerfile and convert.conf into your directory, build the task, run it."
commands = ["task/build-task", "task/run-task"]
files = ["Dockerfile", "convert.conf"]
```

The secrets above are then tied to that role as well.

## Limits

One container at a time per run, no service left running, no compose file, no cluster: a task
starts, works on its directory and ends. Images stay on the Docker machine until you remove
them (`docker image prune`, or `docker image rm talixio-task-<name>`).
