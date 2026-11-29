import { useState } from 'react'
import { Empty, Field, PageHeader, Rich } from '@/components/bits'
import { Chip, Chips, Explain, Filters, ListDetail, Row, RowName, Rows } from '@/components/lists'
import { t, tn } from '@/lib/i18n'
import { href, setParam, useParam } from '@/lib/nav'
import type { Cluster } from '@/lib/store'
import type { PackInfo, TargetInfo } from '@/lib/types'

const short = (name: string) => name.split('/').pop() ?? name
/** The commands of a pack, each once: one allowed with several shapes of arguments comes several times. */
const names = (pack: PackInfo) => [...new Set(pack.commands.map((c) => c.name))]

export function PacksView({ cluster }: { cluster: Cluster }) {
  const packs = cluster.catalogue?.packs ?? []
  const targets = cluster.catalogue?.targets ?? []
  const [search, setSearch] = useState('')
  const chosen = useParam('pack')
  const wanted = search.trim().toLowerCase()
  const shown = packs.filter((p) => !wanted || `${p.name} ${p.description} ${p.roles.join(' ')} ${p.commands.map((c) => c.name).join(' ')}`.toLowerCase().includes(wanted))
  const selected = packs.find((p) => p.name === chosen) ?? shown[0] ?? packs[0]
  const select = (name: string) => setParam('pack', name)

  return (
    <div className="flex flex-col gap-6">
      <PageHeader
        eyebrow={t('Catalogue · Packs')}
        title={t('The installed packs')}
        lead={tn(packs.length, '{n} pack is in service on the master.', '{n} packs are in service on the master.')}
      />
      <Explain title={t('What a pack is')}>
        <Rich text={t('A pack is a folder that brings commands, roles and their files as one unit: a skill the cluster gains. Only the operator installs one, on the machine of the master, with `talixio-agent pack install`; neither the master nor any agent can install, change or remove a pack. This page only reads what is installed.')} />
      </Explain>
      {packs.length === 0 || !selected ? (
        <Empty title={t('No pack installed')}>
          <Rich text={t('On the machine of the master: `./tools.sh pack list` shows the packs that come with the software, `./tools.sh pack install <name>` installs one. Restart the master afterwards.')} />
        </Empty>
      ) : (
        <>
          <Filters label={t('Search')} placeholder={t('Name, role, command…')} value={search} onChange={setSearch} />
          <ListDetail
            list={
              shown.length === 0 ? (
                <Empty title={t('No pack matches')} />
              ) : (
                <Rows heads={[t('Pack'), t('Version'), t('Roles'), t('Commands'), t('Destinations')]}>
                  {shown.map((pack) => (
                    <Row key={pack.name} selected={pack.name === selected.name} onSelect={() => select(pack.name)}>
                      <td>
                        <RowName mono onSelect={() => select(pack.name)}>{pack.name}</RowName>
                        {pack.description && <p className="mt-0.5 line-clamp-2 max-w-sm text-xs text-muted-foreground">{pack.description}</p>}
                      </td>
                      <td className="num">{pack.version}</td>
                      <td><Chips>{pack.roles.map((r) => <Chip key={r} to={href('roles', { role: r })}>{r}</Chip>)}</Chips></td>
                      <td><Chips>{names(pack).map((name) => <Chip key={name} to={href('commandes', { command: name })}>{short(name)}</Chip>)}</Chips></td>
                      <td className="text-muted-foreground">{carriers(pack, targets).join(', ') || '—'}</td>
                    </Row>
                  ))}
                </Rows>
              )
            }
            detail={<PackDetail pack={selected} targets={targets} />}
          />
        </>
      )}
    </div>
  )
}

/** The destinations set up to receive this pack. */
const carriers = (pack: PackInfo, targets: TargetInfo[]) => targets.filter((target) => target.packs.includes(pack.name)).map((target) => target.name)

function PackDetail({ pack, targets }: { pack: PackInfo; targets: TargetInfo[] }) {
  const secrets = [...new Set(pack.commands.flatMap((c) => c.secrets))]
  return (
    <div className="flex flex-col gap-5">
      <div>
        <p className="eyebrow">{t('Installed pack')}</p>
        <h2 className="mt-1 font-mono text-base font-semibold">{pack.name}</h2>
        {pack.description && <p className="mt-1.5">{pack.description}</p>}
      </div>
      <dl className="grid grid-cols-[max-content_minmax(0,1fr)] gap-x-4 gap-y-2.5">
        <Field label={t('Version')}>{pack.version}</Field>
        <Field label={t('Fingerprint')} mono><span title={t('Worked out from every file of the pack: two packs with the same fingerprint are identical.')}>{pack.id.slice(0, 12)}</span></Field>
        <Field label={t('Roles')}>
          <Chips empty={t('none')}>{pack.roles.map((r) => <Chip key={r} to={href('roles', { role: r })} tone="link">{r}</Chip>)}</Chips>
        </Field>
        <Field label={t('Commands')}>
          <Chips empty={t('none')}>{names(pack).map((name) => <Chip key={name} to={href('commandes', { command: name })} tone="link">{short(name)}</Chip>)}</Chips>
        </Field>
        <Field label={t('Files')}>
          <Chips empty={t('none')}>{pack.files.map((f) => <Chip key={f}>{f}</Chip>)}</Chips>
        </Field>
        <Field label={t('Secrets expected')}>
          {secrets.length === 0 ? (
            <span className="text-muted-foreground">{t('none')}</span>
          ) : (
            <>
              <span className="font-mono text-[12.5px]">{secrets.join(', ')}</span>
              <a href={href('secrets')} className="ml-2 text-[13px] underline underline-offset-4">{t('Set them in Secrets')}</a>
            </>
          )}
        </Field>
        <Field label={t('Destinations')}>
          <Chips empty={t('the machine of the master only')}>{carriers(pack, targets).map((name) => <Chip key={name}>{name}</Chip>)}</Chips>
        </Field>
      </dl>
      <p className="border-t pt-4 text-[13px] text-muted-foreground">
        <Rich text={t('To update or remove it, on the machine of the master: `./tools.sh pack install {name}` or `./tools.sh pack remove {name}`, then restart the master.', { name: pack.name })} />
      </p>
    </div>
  )
}
