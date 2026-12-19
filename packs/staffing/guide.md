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

**Measured, not believed** (the audit of the audit): `team_view` and `GET /api/teams` give a dashboard per role,
version and team (missions, share achieved, retries, errors, questions, tokens and minutes a mission, and the tokens
estimated against the real ones). A new version of a role in force is not adopted at once: it runs beside the current
one as `team-trial/<name>` (A/B) until the person adopts or drops it (`POST /api/teams/trials/<name>`, three missions
each before adopting, unless forced). The reviewer is judged on drills (`POST /api/teams/drills`): proposals with a
planted defect (a command too many, a role twice, no measure, an absurd budget) or none, that look like any other; its
detection and false-alarm rates show per version of its role. Auditors get drills too (`"for": "auditor"`): a
made-up branch with one agent to stop planted, or none. A drill a week is enough: a scheduled task can ask for it.

A typical mission for the master: « Compose the team for: <objective>. Spawn staffing/architect, then
staffing/reviewer on its proposal, and tell me the proposal's number. »
