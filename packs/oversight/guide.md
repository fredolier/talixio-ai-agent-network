# Auditor agents: the "oversight" pack

A team of agents drifts: agents that wait for nothing, missions claimed achieved without proof,
the same failure again, instructions that one variant follows better than the other. The
`oversight` pack adds one role, `oversight/auditor`, the outside look of each level on the level
below (PRD J7, R217-R221).

## How it works

- **A level does not audit itself.** A parent runs `audit_tree` on its own subtree: a numbered
  synthesis computed without a model (it costs no token), with the agents worth a look and the
  agents that **could be stopped** (idle for 6 hours with nobody below them, disconnected for an
  hour, or nothing achieved with missions impossible).
- **The auditor is a child of another model.** The parent creates an `oversight/auditor` agent
  with a model other than its own and gives it the synthesis as its mission. The auditor checks
  the numbers, files proposals with `propose_improvement` and reports: findings, agents to stop,
  agents to keep, proposals.
- **The parent decides.** It stops the agents it no longer needs (`stop_agent`) and changes what
  is its own to change. Proposals aimed at the master wait in the improvement notebook for a
  person (the assistant's **My agent team** page, or `POST /api/improvements/{id}`).
- **In cascade.** A lead that runs several agents can do the same for its subtree: what goes up
  is a synthesis, never the exchanges, so the cost does not grow with depth.

The auditor holds no command and no right over the agents: it cannot stop, create or message
one. Give it a small budget (`max_tokens` 100 000 is plenty for a synthesis).

## A weekly audit of the whole team

Install the pack (`talixio-agent pack install oversight`), then add a scheduled task for the
master (web page "Tasks", or `POST /api/tasks`), weekly, for example Monday at 08:00:

> Weekly team audit. Run `audit_tree` with details. Create one agent with the role
> `oversight/auditor`, a model other than yours and `max_tokens` 100000, and give it the
> synthesis as its mission. When it reports, stop the agents it names that you no longer need,
> pass the leads its findings about their own agents, and give me in five lines what you stopped,
> what you kept and what it proposed.

The same text, given to a lead in its instructions, makes the audit run at each level.
