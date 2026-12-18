# Pack "staffing": the team factory

Two roles compose and check the team of agents for an objective (decision 70 of the specification):

- `staffing/architect` receives an objective, or a finding about the team, and files a proposal with
  `propose_team`: roles to create or change (`team/<name>`: description, instructions, commands of installed
  packs, advised model and budget, the installed role it starts from) and roles to retire.
- `staffing/reviewer` checks a proposal with `review_team` (`ok` or `concerns`, with its points). It never
  reviews its own.

The person decides in the assistant (To handle → My agent team) or with `POST /api/teams/proposals/<id>`
(a token with the `approve` scope). An approved role takes effect at once, versioned; a retired role is no
longer offered. A team role brings no program, secret, folder or right: a new program is a pack (the
`workshop` pack submits one for review); whoever creates an agent of a team role gives it folders and budget.

A typical mission for the master: « Compose the team for: <objective>. Spawn staffing/architect, then
staffing/reviewer on its proposal, and tell me the proposal's number. »
