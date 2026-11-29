import { Empty, Field, PageHeader, StatusMark } from '@/components/bits'
import { Chip, Chips } from '@/components/lists'
import { commands, flatMachines, machines, type Machine } from '@/lib/derive'
import { flat } from '@/lib/format'
import { t, tn } from '@/lib/i18n'
import { href, setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'
import { cn } from '@/lib/utils'

const kindLabel = (kind: string) => (kind === 'master' ? t('the master') : kind === 'ssh' ? t('ssh') : kind === 'docker' ? t('container') : t('same network'))

export function MachinesView({ cluster }: { cluster: Cluster }) {
  const root = machines(cluster.tree, cluster.catalogue?.targets ?? [])
  const all = flatMachines(root)
  const chosen = useParam('host')
  const selected = all.find((m) => m.host === chosen) ?? root
  const agents = flat(cluster.tree)
  const working = agents.filter((a) => a.status === 'working').length

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Follow · Machines')}
        title={t('Where the agents run')}
        lead={t('Each machine with its agents and their roles. A machine sits under the one whose agent created agents on it.')}
      >
        <div className="flex flex-wrap gap-2">
          <Chip>{tn(all.length, '{n} machine', '{n} machines')}</Chip>
          <Chip to={href('agents')}>{tn(agents.length, '{n} agent', '{n} agents')}</Chip>
          {working > 0 && <Chip tone="link">{t('{n} working', { n: working })}</Chip>}
        </div>
      </PageHeader>

      <MachineNode machine={root} selected={selected.host} />
      {all.length === 1 && (
        <Empty title={t('One machine so far')}>
          {t('Agents created on another machine, by ssh or in a container, appear here under the machine that created them.')}
        </Empty>
      )}

      <MachineDetail machine={selected} cluster={cluster} />
    </div>
  )
}

function MachineNode({ machine, selected }: { machine: Machine; selected: string }) {
  return (
    <div className="flex flex-col">
      <MachineCard machine={machine} selected={machine.host === selected} />
      {machine.children.length > 0 && (
        <div className="ml-6 border-l border-rail pt-4 pl-6">
          <div className="grid items-start gap-4 md:grid-cols-2 2xl:grid-cols-3">
            {machine.children.map((child) => (
              <div key={child.host} className="relative">
                <span className="absolute top-6 -left-6 block w-6 border-t border-rail" aria-hidden />
                <MachineNode machine={child} selected={selected} />
              </div>
            ))}
          </div>
        </div>
      )}
    </div>
  )
}

function MachineCard({ machine, selected }: { machine: Machine; selected: boolean }) {
  return (
    <section className={cn('max-w-xl rounded-lg border bg-card', selected && 'border-foreground')}>
      <button
        type="button"
        onClick={() => setParam('host', machine.host)}
        aria-pressed={selected}
        className="flex w-full flex-wrap items-center gap-x-3 gap-y-1 rounded-t-lg px-4 py-3 text-left outline-none hover:bg-accent/40 focus-visible:ring-3 focus-visible:ring-ring/50"
      >
        <span className="font-semibold">{machine.host}</span>
        <Chip>{kindLabel(machine.kind)}</Chip>
        <span className="num ml-auto text-xs text-muted-foreground">{machine.ips[0] ?? ''}</span>
      </button>
      <ul>
        {machine.agents.map((agent) => (
          <li key={agent.id} className="flex flex-wrap items-center gap-x-3 gap-y-0.5 border-t px-4 py-2">
            <a href={href('agents', { agent: agent.id })} className="font-medium underline-offset-4 outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50">{agent.name}</a>
            <a href={href('roles', { role: agent.role })} className="text-[13px] text-muted-foreground underline-offset-4 outline-none hover:underline focus-visible:ring-3 focus-visible:ring-ring/50">{agent.role}</a>
            <StatusMark status={agent.status} className="ml-auto" />
          </li>
        ))}
      </ul>
    </section>
  )
}

function MachineDetail({ machine, cluster }: { machine: Machine; cluster: Cluster }) {
  const here = new Set(machine.agents.map((a) => a.id))
  const rolesHere = [...new Set(machine.agents.filter((a) => a.status !== 'stopped').map((a) => a.role))]
  const available = commands(cluster.tree, cluster.catalogue).filter((c) => c.agents.some((a) => here.has(a.id)))
  const byPack = new Map<string, number>()
  available.forEach((c) => byPack.set(c.pack, (byPack.get(c.pack) ?? 0) + 1))
  const targets = cluster.catalogue?.targets ?? []
  return (
    <section className="rounded-lg border bg-card p-5" aria-live="polite">
      <p className="eyebrow">{t('Machine')}</p>
      <h2 className="mt-1 text-lg font-semibold tracking-tight">{machine.host}</h2>
      <dl className="mt-4 grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-2.5">
        <Field label={t('Kind')}>{kindLabel(machine.kind)}</Field>
        <Field label={t('System')}>{machine.os || '—'}</Field>
        <Field label={t('Addresses')} mono>{machine.ips.join(', ') || '—'}</Field>
        <Field label={t('Agents')}>
          <Chips>{machine.agents.map((a) => <Chip key={a.id} to={href('agents', { agent: a.id })} tone="link">{a.name}</Chip>)}</Chips>
        </Field>
        <Field label={t('Roles in service')}>
          <Chips empty={t('none')}>{rolesHere.map((r) => <Chip key={r} to={href('roles', { role: r })} tone="link">{r}</Chip>)}</Chips>
        </Field>
        <Field label={t('Commands held here')}>
          <Chips empty={t('none')}>
            {[...byPack].map(([pack, n]) => (
              <Chip key={pack} to={href('commandes', { host: machine.host })}>{pack || t('configuration')} · {n}</Chip>
            ))}
          </Chips>
        </Field>
        {machine.targets.length > 0 && (
          <Field label={t('Reached through')}>
            <Chips>{machine.targets.map((name) => <Chip key={name}>{t('destination “{name}”', { name })}</Chip>)}</Chips>
          </Field>
        )}
        {machine.kind === 'master' && (
          <Field label={t('Destinations')}>
            <Chips empty={t('none: every agent runs on this machine')}>
              {targets.map((target) => (
                <Chip key={target.name} title={target.host ?? target.image ?? ''}>{target.name} · {target.kind === 'ssh' ? t('ssh') : t('container')}</Chip>
              ))}
            </Chips>
            <p className="mt-1.5 text-[13px] text-muted-foreground">{t('A destination is a place, named in the configuration of the master, where it may create agents: another machine by ssh, or a container.')}</p>
          </Field>
        )}
      </dl>
    </section>
  )
}
