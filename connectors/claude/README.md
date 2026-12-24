# Talixio Fleet for Claude

A small MCP server that lets Claude drive your fleet: read its state, give a mission, follow it, stop it. One
extension file for Claude Desktop; no dependency, nothing to open on the Internet: it runs on your computer and calls
the master's JSON API from there.

| Tool | What it does |
|---|---|
| `fleet_status` | Agents, running missions, what waits for a person, last errors, today's tokens |
| `fleet_missions`, `fleet_mission` | The missions; one in full, with its result, evidence and the master's thread |
| `fleet_start_mission` | Gives a mission: an objective and a criterion that can be checked |
| `fleet_stop_mission` | Stops a mission |
| `fleet_message` | Writes to the master |
| `fleet_activity` | The journal, from the last event read |
| `fleet_approvals`, `fleet_team` | What waits for a person; roles and team proposals (read only) |
| `fleet_spend`, `fleet_audit` | Tokens per day and model; each agent's indicators |

**What it cannot do.** Answer an approval, decide on a team or an improvement, change a model, a key, a secret or a
scheduled task. No tool does it, and the `message` token is refused by the master for all of them. A token that approves
or administers is refused by the connector itself.

Talixio AI Assistant talks to the same API: a mission given on one side is seen, followed and stopped on the other.

## Set it up

1. On the master, make a token for Claude alone (shown once, starts with `txm_`):

   ```bash
   sudo -u talixio-agent /opt/talixio/talixio-agent token add claude --scope message --state-dir /var/lib/talixio/.talixio
   ```

2. Double-click `talixio-fleet.mcpb`, then give the fleet's address (`https://…`, the origin alone) and the token. Claude
   Desktop keeps the token in the system's secure storage. The address needs a certificate this computer recognises.
3. Ask Claude: "How is my fleet doing?"

To cut the access at once, on the master: `… token remove claude --state-dir /var/lib/talixio/.talixio`.

Claude reaches the fleet only while this computer is on and Claude Desktop is open. The missions go on without it.

## Build and test

```bash
npx @anthropic-ai/mcpb pack connectors/claude talixio-fleet.mcpb
cargo test --test claude_connector
```

Outside Claude Desktop, any MCP client can start `node server/index.js` with `FLEET_URL` and `FLEET_TOKEN` in its environment.
