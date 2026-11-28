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
- Images are named `talixio-task-<name>`, and `talixio-nettask-<name>` for a role whose tasks
  have network: an agent cannot replace an image of a pack, and an agent without network
  cannot replace an image that runs with network. Agents of the same kind do share names: one
  can rebuild a task another runs.

What a build reaches, on the machine that holds that Docker, and that nothing here stops:
every image stored there (`FROM`, `COPY --from`), web addresses that machine alone can reach,
its own included (`ADD http://127.0.0.1...`), the network, and as much disk, memory and time
(13 minutes) as it takes. A run can fill the disk of that Docker for as long as it lasts. This
is why that machine should hold nothing else.

## Where: a Docker of its own (recommended)

Prepare one machine or virtual machine with Docker, and an account that may use it. Then, on the
master, "Secrets" page, add one secret for the command `task/build-task` and one for
`task/run-task`, for the roles you use:

- `TASK_SSH_KEY`: the private key, encoded on one line (`base64 -w0 < key`).
- `TASK_SSH_HOST`: `user@host` or `user@host:port`.
- `TASK_SSH_HOSTKEY`: the machine's public key, `ssh-ed25519 AAAA...` (from
  `ssh-keyscan -t ed25519 host`, without the host name). Another key is refused.
- `TASK_NETWORK`: `open` to give the containers of that role the network. Leave it out for
  `task/worker`. For `task/worker-net`, set it on both commands, in a secret tied to that role
  only: its images are then kept apart from those of roles without network.
- `TASK_MEMORY` (run-task only): for example `4g`. 2 GiB without it.

The master then needs the `docker` and `ssh` commands and nothing else: do not give it the
Docker socket of its own machine (start it without `TALIXIO_DOCKER=1`). Whatever goes wrong in
a build or a run happens on that other machine: keep nothing else there.

## Where: the master's own Docker (trials)

Add the secret `TASK_SSH_KEY` with the value `this-machine`, for both commands. They then use
the Docker the master was given (`TALIXIO_DOCKER=1`). Builds run on the machine that holds the
master, its keys and your data, and read every image stored there; whoever takes the master
over commands that machine. Runs never get the network in this mode.

Without any secret the commands refuse to run: a build never lands on the master's machine
because a key failed to arrive.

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

The secrets above are then tied to that role as well. Such a role is not narrower than
`task/worker`: its agent holds the same two commands, and may build another Dockerfile than
the one it was given. The files of a role are not confidential either: an agent that may
create the role can read them through it.

## Limits

One container at a time per run, no service left running, no compose file, no cluster: a task
starts, works on its directory and ends, ten minutes at most. A run stopped by force can leave
its container behind: the next run removes those older than twenty minutes. Images stay on the Docker machine until you remove
them (`docker image prune`, or `docker image rm talixio-task-<name>`), and so does the build cache (`docker builder prune`).
