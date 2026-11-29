import { useMemo, useState } from 'react'
import { Empty, Field, PageHeader, RuleLine, StatusMark } from '@/components/bits'
import { Chip, Chips, Filters, ListDetail, Pick, Row, RowName, Rows } from '@/components/lists'
import { roles, type RoleRow } from '@/lib/derive'
import { moment } from '@/lib/format'
import { t, tn } from '@/lib/i18n'
import { href, setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'

const short = (command: string) => command.split('/').pop() ?? command

export function RolesView({ cluster }: { cluster: Cluster }) {
  const all = useMemo(() => roles(cluster.tree, cluster.installedRoles, cluster.catalogue), [cluster.tree, cluster.installedRoles, cluster.catalogue])
  const [search, setSearch] = useState('')
  const [pack, setPack] = useState('')
  const command = useParam('command')
  const chosen = useParam('role')
  const packs = [...new Set(all.map((r) => r.pack).filter(Boolean))].sort()
  const commandsUsed = [...new Set(all.flatMap((r) => r.commands))].sort()
  const wanted = search.trim().toLowerCase()
  const shown = all.filter(
    (r) =>
      (!pack || (pack === '-' ? !r.pack : r.pack === pack)) &&
      (!command || r.commands.includes(command)) &&
      (!wanted || `${r.name} ${r.pack} ${r.commands.join(' ')} ${r.installed?.description ?? ''}`.toLowerCase().includes(wanted)),
  )
  const selected = all.find((r) => r.name === chosen) ?? shown[0] ?? all[0]
  const select = (name: string) => setParam('role', name)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Catalogue · Roles')}
        title={t('The roles')}
        lead={t('Every role an agent can bear: where it comes from, the commands it uses, and where it runs now. A role installed by a pack is given by the master as it is; the others are named by the master or by an agent.')}
      />
      <Filters label={t('Search')} placeholder={t('Name, command used, pack…')} value={search} onChange={setSearch}>
        <Pick label={t('Pack')} value={pack} onChange={setPack} options={[{ value: '', label: t('All') }, ...packs.map((p) => ({ value: p, label: p })), { value: '-', label: t('Not from a pack') }]} />
        <Pick label={t('Uses the command')} value={command} onChange={(v) => setParam('command', v)} options={[{ value: '', label: t('Any') }, ...commandsUsed.map((c) => ({ value: c, label: c }))]} />
      </Filters>
      {all.length === 0 || !selected ? (
        <Empty title={t('No role yet')}>{t('Install a pack on the machine of the master, or ask the master to create an agent: its role appears here.')}</Empty>
      ) : (
        <ListDetail
          list={
            shown.length === 0 ? (
              <Empty title={t('No role matches')} />
            ) : (
              <Rows heads={[t('Role'), t('Pack'), t('Commands used'), t('Agents running'), t('Machines')]}>
                {shown.map((role) => (
                  <Row key={role.name} selected={role.name === selected.name} onSelect={() => select(role.name)}>
                    <td><RowName mono onSelect={() => select(role.name)}>{role.name}</RowName></td>
                    <td>{role.pack ? <a href={href('paquets', { pack: role.pack })} onClick={(e) => e.stopPropagation()} className="underline-offset-4 hover:underline">{role.pack}</a> : <span className="text-muted-foreground">—</span>}</td>
                    <td><Chips>{role.commands.map((c) => <Chip key={c} to={href('commandes', { command: c })}>{short(c)}</Chip>)}</Chips></td>
                    <td className="num">{role.agents.length}</td>
                    <td className="text-muted-foreground">{role.hosts.join(', ') || '—'}</td>
                  </Row>
                ))}
              </Rows>
            )
          }
          detail={<RoleDetail role={selected} cluster={cluster} />}
        />
      )}
    </div>
  )
}

function RoleDetail({ role, cluster }: { role: RoleRow; cluster: Cluster }) {
  const made = (cluster.roles ?? []).filter((entry) => entry.role === role.name)
  // a command allowed with several shapes of arguments comes several times: once here
  const secrets = (cluster.catalogue?.packs ?? []).flatMap((p) => p.commands).filter((c, index, all) => role.commands.includes(c.name) && c.secrets.length > 0 && all.findIndex((o) => o.name === c.name) === index)
  return (
    <div className="flex flex-col gap-5">
      <div>
        <p className="eyebrow">{role.installed ? t('Installed role') : t('Role named by an agent')}</p>
        <h2 className="mt-1 font-mono text-base font-semibold">{role.name}</h2>
        {role.installed?.description && <p className="mt-1.5">{role.installed.description}</p>}
      </div>

      <div>
        <p className="eyebrow">{t('Where it runs now')}</p>
        {role.agents.length === 0 ? (
          <p className="mt-2 text-muted-foreground">{t('No agent bears this role at the moment.')}</p>
        ) : (
          <ul className="mt-2 flex flex-col gap-3 border-l border-rail pl-4">
            {role.hosts.map((host) => (
              <li key={host}>
                <a href={href('machines', { host })} className="font-medium underline underline-offset-4">{host}</a>
                <ul className="mt-1 flex flex-col gap-1">
                  {role.agents.filter((a) => a.host === host).map((agent) => (
                    <li key={agent.id} className="flex flex-wrap items-center gap-x-3 gap-y-0.5">
                      <a href={href('agents', { agent: agent.id })} className="underline-offset-4 hover:underline">{agent.name}</a>
                      <StatusMark status={agent.status} />
                      {agent.children.length > 0 && <span className="text-xs text-muted-foreground">{tn(agent.children.length, 'created {n} agent', 'created {n} agents')}</span>}
                    </li>
                  ))}
                </ul>
              </li>
            ))}
          </ul>
        )}
      </div>

      <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-2.5 border-t pt-4">
        {role.installed && (
          <Field label={t('Pack')}>
            <a href={href('paquets', { pack: role.pack })} className="underline underline-offset-4">{role.pack}</a> · {t('version {version}', { version: role.installed.version })}
          </Field>
        )}
        <Field label={t('Commands used')}>
          <Chips empty={t('no command')}>{role.commands.map((c) => <Chip key={c} to={href('commandes', { command: c })} tone="link">{c}</Chip>)}</Chips>
        </Field>
        {role.installed && (
          <Field label={t('Files')}>
            <Chips empty={t('none')}>{role.files.map((f) => <Chip key={f}>{f}</Chip>)}</Chips>
          </Field>
        )}
        {secrets.length > 0 && (
          <Field label={t('Secrets expected')}>
            <ul className="flex flex-col gap-1">
              {secrets.map((c) => (
                <li key={c.name}><span className="font-mono text-[12.5px]">{c.secrets.join(', ')}</span> <span className="text-muted-foreground">{t('for {command}', { command: short(c.name) })}</span></li>
              ))}
            </ul>
            <a href={href('secrets')} className="mt-1 inline-block text-[13px] underline underline-offset-4">{t('Set them in Secrets')}</a>
          </Field>
        )}
        {(role.installed?.model || role.installed?.target) && (
          <Field label={t('Recommended')}>
            {[role.installed.model && t('model {model}', { model: role.installed.model }), role.installed.target && t('destination “{name}”', { name: role.installed.target })].filter(Boolean).join(' · ')}
          </Field>
        )}
        {role.installed && (
          <Field label={t('Instructions')}>
            <details>
              <summary className="cursor-pointer text-muted-foreground">{t('Read the instructions given to the agent')}</summary>
              <p className="mt-2 whitespace-pre-wrap">{role.installed.instructions}</p>
              {role.installed.exec.length > 0 && (
                <ul className="mt-3 flex flex-col gap-1">
                  {role.installed.exec.map((rule, index) => (
                    <li key={index} title={rule.program}><RuleLine rule={{ ...rule, program: short(rule.program) }} /></li>
                  ))}
                </ul>
              )}
            </details>
          </Field>
        )}
      </dl>

      {made.length > 0 && (
        <div className="border-t pt-4">
          <p className="eyebrow">{tn(made.length, '{n} agent created with this role', '{n} agents created with this role')}</p>
          <ul className="mt-2 flex flex-col gap-3">
            {made.slice(-8).reverse().map((entry) => (
              <li key={entry.agent_id}>
                <div className="flex flex-wrap items-baseline gap-x-3">
                  <span className="font-medium">{entry.name}</span>
                  <span className="num text-xs text-muted-foreground">{moment(entry.first_seen_ms)}</span>
                  {entry.unverified && <span className="text-xs text-st-off" title={t('What this agent declares exceeds what its parent can grant.')}>{t('inconsistent declaration')}</span>}
                </div>
                {entry.objective && <p className="mt-0.5 line-clamp-3 text-[13px] whitespace-pre-wrap text-muted-foreground">{entry.objective}</p>}
              </li>
            ))}
          </ul>
        </div>
      )}
    </div>
  )
}
