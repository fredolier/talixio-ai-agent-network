// What the lists show is worked out here from what the master returns: machines from the
// tree of agents, commands and roles from the installed packs, and who uses what.

import { flat } from './format'
import type { Agent, CatalogueData, ExecRule, InstalledRole, PackCommand, TargetInfo } from './types'

export interface Machine {
  host: string
  os: string
  ips: string[]
  agents: Agent[]
  /** The machine whose agent created the first agent here; `null` for the master's machine. */
  parent: string | null
  /** How agents got here: `master`, `ssh`, `docker`, or `local` when unknown. */
  kind: string
  /** The destinations of the configuration that lead here. */
  targets: string[]
  children: Machine[]
}

const running = (agent: Agent) => agent.status !== 'stopped'

/** The machines of the cluster, as a tree: who created agents where. */
export function machines(tree: Agent, targets: TargetInfo[]): Machine {
  const all = flat(tree)
  const byId = new Map(all.map((a) => [a.id, a]))
  const byHost = new Map<string, Machine>()
  for (const agent of all) {
    let machine = byHost.get(agent.host)
    if (!machine) {
      const parent = agent.parent_id ? (byId.get(agent.parent_id)?.host ?? null) : null
      machine = { host: agent.host, os: agent.os, ips: agent.ips, agents: [], parent: parent === agent.host ? null : parent, kind: agent.depth === 0 ? 'master' : 'local', targets: [], children: [] }
      byHost.set(agent.host, machine)
    }
    machine.agents.push(agent)
    const target = targets.find((t) => t.name === agent.target)
    if (target && !machine.targets.includes(target.name)) {
      machine.targets.push(target.name)
      if (machine.kind !== 'master') machine.kind = target.kind
    }
  }
  const root = byHost.get(tree.host)!
  for (const machine of byHost.values()) {
    if (machine === root) continue
    const parent = (machine.parent && byHost.get(machine.parent)) || root
    parent.children.push(machine)
  }
  return root
}

export const flatMachines = (root: Machine, out: Machine[] = []): Machine[] => {
  out.push(root)
  root.children.forEach((child) => flatMachines(child, out))
  return out
}

export interface CommandRow {
  /** `pack/program` for a command of a pack, the program's path otherwise. */
  name: string
  /** The short name shown in lists. */
  label: string
  program: string
  /** Empty: written in the master's configuration, not brought by a pack. */
  pack: string
  description: string
  /** Its rules: one per shape of arguments allowed. The program is the short name. */
  rules: ExecRule[]
  secrets: string[]
  env: string[]
  timeout: number | null
  roles: string[]
  /** The destinations whose ceiling allows it. */
  targets: string[]
  /** The agents that hold it now. */
  agents: Agent[]
}

/** Every command the cluster may run: those of the installed packs, then the master's own. */
export function commands(tree: Agent, catalogue: CatalogueData | null): CommandRow[] {
  const all = flat(tree).filter(running)
  const holders = (program: string) => all.filter((a) => (a.capabilities.exec ?? []).some((r) => r.program === program))
  const targetsOf = (program: string) => (catalogue?.targets ?? []).filter((t) => t.commands.includes(program)).map((t) => t.name)
  const rows: CommandRow[] = []
  const known = new Set<string>()
  for (const pack of catalogue?.packs ?? []) {
    for (const command of pack.commands) {
      known.add(command.program)
      // a command allowed with several shapes of arguments comes once per shape: one row
      const same = rows.find((row) => row.name === command.name)
      if (same) {
        same.rules.push(fromPack(command).rules[0])
        same.description ||= command.description
        continue
      }
      rows.push({ ...fromPack(command), pack: pack.name, targets: targetsOf(command.program), agents: holders(command.program) })
    }
  }
  for (const rule of tree.capabilities.exec ?? []) {
    if (known.has(rule.program)) continue
    const same = rows.find((row) => row.name === rule.program)
    if (same) {
      same.rules.push({ ...rule, program: same.label })
      continue
    }
    rows.push({
      name: rule.program,
      label: rule.program.split('/').pop() ?? rule.program,
      program: rule.program,
      pack: '',
      description: '',
      rules: [{ ...rule, program: rule.program.split('/').pop() ?? rule.program }],
      secrets: [],
      env: [],
      timeout: null,
      roles: [],
      targets: targetsOf(rule.program),
      agents: holders(rule.program),
    })
  }
  return rows
}

const fromPack = (command: PackCommand) => ({
  name: command.name,
  label: command.name.split('/').pop() ?? command.name,
  program: command.program,
  description: command.description,
  rules: [{ program: command.name.split('/').pop() ?? command.name, args: command.args } as ExecRule],
  secrets: command.secrets,
  env: command.env,
  timeout: command.timeout,
  roles: command.roles,
})

export interface RoleRow {
  name: string
  /** Empty: a role the master, or an agent, named itself; not installed. */
  pack: string
  installed: InstalledRole | null
  /** The commands it uses, by `pack/program`. */
  commands: string[]
  files: string[]
  /** The agents that bear it now, and the machines they run on. */
  agents: Agent[]
  hosts: string[]
}

/** Every role: the installed ones, then those borne by an agent without being installed. */
export function roles(tree: Agent, installed: InstalledRole[], catalogue: CatalogueData | null): RoleRow[] {
  const all = flat(tree).filter(running)
  const nameOf = new Map<string, string>()
  for (const pack of catalogue?.packs ?? []) for (const command of pack.commands) nameOf.set(command.program, command.name)
  const row = (name: string, role: InstalledRole | null): RoleRow => {
    const agents = all.filter((a) => a.role === name)
    return {
      name,
      pack: role?.pack ?? '',
      installed: role,
      commands: [...new Set((role?.exec ?? []).map((r) => nameOf.get(r.program) ?? r.program))],
      files: role?.files ?? [],
      agents,
      hosts: [...new Set(agents.map((a) => a.host))],
    }
  }
  const rows = installed.map((role) => row(role.name, role))
  const seen = new Set(rows.map((r) => r.name))
  for (const agent of all) {
    if (seen.has(agent.role)) continue
    seen.add(agent.role)
    rows.push(row(agent.role, null))
  }
  return rows
}
