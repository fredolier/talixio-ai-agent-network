import { useState } from 'react'
import { Empty, PageHeader, StatusMark } from '@/components/bits'
import { Filters, ListDetail, Pick, Row, RowName, Rows } from '@/components/lists'
import { count, flat, statusLabel } from '@/lib/format'
import { t, tn } from '@/lib/i18n'
import { href, setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'
import { cn } from '@/lib/utils'
import { AgentDetail, AgentRow } from '@/views/AgentParts'

export function AgentsView({ cluster }: { cluster: Cluster }) {
  const all = flat(cluster.tree)
  const [search, setSearch] = useState('')
  const [role, setRole] = useState('')
  const [state, setState] = useState('alive')
  const [tree, setTree] = useState(false)
  const host = useParam('host')
  const chosen = useParam('agent')
  const selected = all.find((a) => a.id === chosen) ?? cluster.tree
  const byId = new Map(all.map((a) => [a.id, a]))
  const hosts = [...new Set(all.map((a) => a.host))].sort()
  const rolesList = [...new Set(all.map((a) => a.role))].sort()
  const wanted = search.trim().toLowerCase()
  const shown = all.filter(
    (a) =>
      (!host || a.host === host) &&
      (!role || a.role === role) &&
      (state === 'all' || (state === 'alive' ? a.status !== 'stopped' : a.status === state)) &&
      (!wanted || `${a.name} ${a.role} ${a.host} ${a.model}`.toLowerCase().includes(wanted)),
  )
  const select = (id: string) => setParam('agent', id)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Follow · Agents')}
        title={t('Every agent, whatever its machine')}
        lead={t('{agents} on {machines}. Choose one to see what it is allowed to do, or to stop it.', {
          agents: tn(all.length, '{n} agent', '{n} agents'),
          machines: tn(hosts.length, '{n} machine', '{n} machines'),
        })}
      >
        <div role="group" aria-label={t('View')} className="inline-flex overflow-hidden rounded-md border">
          {[[false, t('List')], [true, t('Tree')]].map(([mode, label]) => (
            <button
              key={String(mode)}
              type="button"
              onClick={() => setTree(mode as boolean)}
              aria-pressed={tree === mode}
              className={cn('px-3.5 py-2 text-sm outline-none focus-visible:ring-3 focus-visible:ring-ring/50', tree === mode ? 'bg-accent font-medium' : 'text-muted-foreground hover:text-foreground')}
            >
              {label as string}
            </button>
          ))}
        </div>
      </PageHeader>

      {!tree && (
        <Filters label={t('Search')} placeholder={t('Name, role, machine, model…')} value={search} onChange={setSearch}>
          <Pick label={t('Machine')} value={host} onChange={(v) => setParam('host', v)} options={[{ value: '', label: t('All') }, ...hosts.map((h) => ({ value: h, label: h }))]} />
          <Pick label={t('Role')} value={role} onChange={setRole} options={[{ value: '', label: t('All') }, ...rolesList.map((r) => ({ value: r, label: r }))]} />
          <Pick
            label={t('State')}
            value={state}
            onChange={setState}
            options={[
              { value: 'alive', label: t('Running') },
              { value: 'working', label: statusLabel('working') },
              { value: 'idle', label: statusLabel('idle') },
              { value: 'stopped', label: statusLabel('stopped') },
              { value: 'all', label: t('All') },
            ]}
          />
        </Filters>
      )}

      <ListDetail
        list={
          tree ? (
            <ul className="flex flex-col" aria-label={t('Agents')}>
              {all.map((agent) => <AgentRow key={agent.id} agent={agent} selected={agent.id === selected.id} onSelect={() => select(agent.id)} />)}
            </ul>
          ) : shown.length === 0 ? (
            <Empty title={t('No agent matches')} />
          ) : (
            <Rows heads={[t('Agent'), t('Role'), t('Machine'), t('State'), t('Created by'), t('Tokens')]}>
              {shown.map((agent) => (
                <Row key={agent.id} selected={agent.id === selected.id} onSelect={() => select(agent.id)}>
                  <td><RowName onSelect={() => select(agent.id)}>{agent.name}</RowName></td>
                  <td><a href={href('roles', { role: agent.role })} onClick={(e) => e.stopPropagation()} className="underline-offset-4 hover:underline">{agent.role}</a></td>
                  <td><a href={href('machines', { host: agent.host })} onClick={(e) => e.stopPropagation()} className="underline-offset-4 hover:underline">{agent.host}</a></td>
                  <td><StatusMark status={agent.status} /></td>
                  <td className="text-muted-foreground">{agent.parent_id ? (byId.get(agent.parent_id)?.name ?? '—') : '—'}</td>
                  <td className="num text-right">{count(agent.tokens_used)}</td>
                </Row>
              ))}
            </Rows>
          )
        }
        detail={<AgentDetail key={selected.id} agent={selected} cluster={cluster} />}
      />
    </div>
  )
}
