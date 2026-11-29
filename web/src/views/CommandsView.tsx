import { useMemo, useState } from 'react'
import { ShieldCheck } from 'lucide-react'
import { Empty, Field, PageHeader, Rich, RuleLine, StatusMark } from '@/components/bits'
import { Chip, Chips, Filters, ListDetail, Pick, Row, RowName, Rows } from '@/components/lists'
import { Badge } from '@/components/ui/badge'
import { commands, type CommandRow } from '@/lib/derive'
import { sameRule } from '@/lib/format'
import { t, tn, tx } from '@/lib/i18n'
import { href, setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'

/** What makes a delegated command safe, in the order it is checked. */
const GUARDS = [
  [tx('Nothing by default'), tx('An agent without a rule cannot run any command: the tool is not even offered to it.')],
  [tx('Never more than the parent'), tx('A parent only delegates a rule it holds itself: same program, same folder, same arguments. If its own are free, it can restrict them for the child, never the reverse.')],
  [tx('Exact program, no interpreter'), tx('The program is named by its absolute path and started directly, without going through a shell: no “;”, “|” or “$( )”.')],
  [tx('Arguments in their place'), tx('Each argument is compared with the rule, position by position. A free argument can never start with “-”: it does not become an option.')],
  [tx('Paths checked again'), tx('A {read} or {write} argument must be a path the agent is allowed to read or write, links resolved; the key folders are always forbidden.')],
  [tx('Checked on every call'), tx('The rule is read again for every command, not once and for all. The command runs without the secret variables of the master, 120 s at most, and everything it started is killed with it.')],
] as const

export function CommandsView({ cluster }: { cluster: Cluster }) {
  const all = useMemo(() => commands(cluster.tree, cluster.catalogue), [cluster.tree, cluster.catalogue])
  const [search, setSearch] = useState('')
  const [pack, setPack] = useState('')
  const host = useParam('host')
  const chosen = useParam('command')
  const packs = [...new Set(all.map((c) => c.pack).filter(Boolean))].sort()
  const hosts = [...new Set(all.flatMap((c) => c.agents.map((a) => a.host)))].sort()
  const wanted = search.trim().toLowerCase()
  const shown = all.filter(
    (c) =>
      (!pack || (pack === '-' ? !c.pack : c.pack === pack)) &&
      (!host || c.agents.some((a) => a.host === host)) &&
      (!wanted || `${c.name} ${c.program} ${c.description} ${c.roles.join(' ')}`.toLowerCase().includes(wanted)),
  )
  const selected = all.find((c) => c.name === chosen) ?? shown[0] ?? all[0]
  const free = all.filter((c) => c.rules.some((r) => r.args == null)).length
  const select = (name: string) => setParam('command', name)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Catalogue · Commands')}
        title={t('What the cluster is allowed to run')}
        lead={
          all.length
            ? t('The master holds {commands}: those of the installed packs and those written in its configuration file. It alone decides which ones it hands over, and to whom.', {
                commands: tn(all.length, '{n} command', '{n} commands'),
              })
            : t('The master holds no command: no agent in the cluster can run any.')
        }
      >
        {free > 0 && <Badge variant="destructive">{tn(free, '{n} rule with free arguments', '{n} rules with free arguments')}</Badge>}
      </PageHeader>

      {all.length === 0 || !selected ? (
        <Empty title={t('No command allowed')}>
          <Rich text={t('Install a pack on the machine of the master, or add rules in the `[capabilities]` section of its configuration file, then restart it.')} />
        </Empty>
      ) : (
        <>
          <Filters label={t('Search')} placeholder={t('Name, program, role…')} value={search} onChange={setSearch}>
            <Pick label={t('Pack')} value={pack} onChange={setPack} options={[{ value: '', label: t('All') }, ...packs.map((p) => ({ value: p, label: p })), { value: '-', label: t('Not from a pack') }]} />
            <Pick label={t('Held on the machine')} value={host} onChange={(v) => setParam('host', v)} options={[{ value: '', label: t('Any') }, ...hosts.map((h) => ({ value: h, label: h }))]} />
          </Filters>
          <ListDetail
            list={
              shown.length === 0 ? (
                <Empty title={t('No command matches')} />
              ) : (
                <Rows heads={[t('Command'), t('Pack'), t('Arguments'), t('Roles that use it'), t('Agents')]}>
                  {shown.map((command) => (
                    <Row key={command.name} selected={command.name === selected.name} onSelect={() => select(command.name)}>
                      <td>
                        <RowName mono onSelect={() => select(command.name)}>{command.label}</RowName>
                        {command.description && <p className="mt-0.5 line-clamp-2 max-w-xs text-xs text-muted-foreground">{command.description}</p>}
                      </td>
                      <td>{command.pack ? <a href={href('paquets', { pack: command.pack })} onClick={(e) => e.stopPropagation()} className="underline-offset-4 hover:underline">{command.pack}</a> : <span className="text-muted-foreground">—</span>}</td>
                      <td><div className="flex flex-col gap-1">{command.rules.map((rule, index) => <RuleLine key={index} rule={{ ...rule, program: '' }} className="flex-nowrap" />)}</div></td>
                      <td><Chips>{command.roles.map((r) => <Chip key={r} to={href('roles', { role: r })}>{r}</Chip>)}</Chips></td>
                      <td className="num">{command.agents.length}</td>
                    </Row>
                  ))}
                </Rows>
              )
            }
            detail={<CommandDetail command={selected} />}
          />
        </>
      )}

      <section className="rounded-lg border bg-card p-5">
        <p className="eyebrow flex items-center gap-1.5"><ShieldCheck className="size-3.5" /> {t('How a child is kept in check')}</p>
        <ol className="mt-4 grid gap-x-8 gap-y-4 md:grid-cols-2 xl:grid-cols-3">
          {GUARDS.map(([title, body], index) => (
            <li key={title} className="grid grid-cols-[1.5rem_minmax(0,1fr)] gap-x-2">
              <span className="num text-xs text-muted-foreground">{String(index + 1).padStart(2, '0')}</span>
              <div>
                <p className="font-medium">{t(title)}</p>
                <p className="mt-0.5 text-[13px] text-muted-foreground">{t(body)}</p>
              </div>
            </li>
          ))}
        </ol>
        <p className="mt-5 border-t pt-4 text-[13px] text-muted-foreground">
          {t('Known limit: an allowed command runs with the permissions of the account of the agent. Only allow commands whose every effect you accept, and run the master under a dedicated account.')}
        </p>
      </section>
    </div>
  )
}

function CommandDetail({ command }: { command: CommandRow }) {
  return (
    <div className="flex flex-col gap-5">
      <div>
        <p className="eyebrow">{command.pack ? t('Command of a pack') : t('Command of the configuration')}</p>
        <h2 className="mt-1 font-mono text-base font-semibold [overflow-wrap:anywhere]">{command.name}</h2>
        {command.description && <p className="mt-1.5">{command.description}</p>}
      </div>
      <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-2.5">
        <Field label={tn(command.rules.length, 'Rule', 'Rules')}><div className="flex flex-col gap-1.5">{command.rules.map((rule, index) => <RuleLine key={index} rule={rule} />)}</div></Field>
        <Field label={t('Program')} mono>{command.program}</Field>
        {command.pack && <Field label={t('Pack')}><a href={href('paquets', { pack: command.pack })} className="underline underline-offset-4">{command.pack}</a></Field>}
        <Field label={t('Roles that use it')}>
          <Chips empty={t('no installed role')}>{command.roles.map((r) => <Chip key={r} to={href('roles', { role: r })} tone="link">{r}</Chip>)}</Chips>
        </Field>
        <Field label={t('Secrets expected')}>
          {command.secrets.length === 0 ? (
            <span className="text-muted-foreground">{t('none')}</span>
          ) : (
            <>
              <span className="font-mono text-[12.5px]">{command.secrets.join(', ')}</span>
              <a href={href('secrets')} className="ml-2 text-[13px] underline underline-offset-4">{t('Set them in Secrets')}</a>
            </>
          )}
        </Field>
        {command.env.length > 0 && <Field label={t('Variables kept')} mono>{command.env.join(', ')}</Field>}
        {command.timeout != null && <Field label={t('Time limit')}>{t('{n} s', { n: command.timeout })}</Field>}
        <Field label={t('Destinations')}>
          <Chips empty={t('the machine of the master only')}>{command.targets.map((name) => <Chip key={name}>{name}</Chip>)}</Chips>
        </Field>
      </dl>
      <div className="border-t pt-4">
        <p className="eyebrow">{t('Who holds it now')}</p>
        {command.agents.length === 0 ? (
          <p className="mt-2 text-muted-foreground">{t('No agent holds it at the moment.')}</p>
        ) : (
          <ul className="mt-2 flex flex-col gap-2">
            {command.agents.map((agent) => {
              const own = (agent.capabilities.exec ?? []).filter((r) => r.program === command.program)
              const master = agent.depth === 0
              return (
                <li key={agent.id} className="flex flex-wrap items-center gap-x-3 gap-y-1">
                  <a href={href('agents', { agent: agent.id })} className="font-medium underline-offset-4 hover:underline">{agent.name}</a>
                  <a href={href('machines', { host: agent.host })} className="text-xs text-muted-foreground underline-offset-4 hover:underline">{agent.host}</a>
                  <StatusMark status={agent.status} />
                  {!master && own.map((rule, index) =>
                    command.rules.some((held) => sameRule(rule, { ...rule, args: held.args })) ? (
                      <span key={index} className="text-xs text-muted-foreground">{t('as is')}</span>
                    ) : (
                      <span key={index} className="inline-flex flex-wrap items-center gap-1.5 text-xs text-muted-foreground">
                        {t('restricted to')} <RuleLine rule={{ ...rule, program: command.label }} className="text-foreground" />
                      </span>
                    ),
                  )}
                </li>
              )
            })}
          </ul>
        )}
      </div>
    </div>
  )
}
